//! How much one visitor, one connection and everybody together may use.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct Limits {
    /// Connections at the same time
    pub connections: usize,
    /// Connections at the same time from one address
    pub for_one_address: usize,
    /// Requests in a second from one address; ten times as many at once
    pub requests: u32,
    /// Bytes in one message
    pub message: usize,
    /// Messages and bytes that wait for one receiver
    pub waiting: usize,
    pub waiting_bytes: usize,
    /// Bytes that wait for all receivers together
    pub all_bytes: usize,
    /// Messages and bytes one browser may send in a second; double at once
    pub messages: u32,
    pub bytes: u32,
    /// Browsers connected to one computer; half as many from one address
    pub browsers: usize,
    /// How long a room for pairing stays open
    pub room: Duration,
    /// How long a computer waits for one slow browser before that one is
    /// disconnected
    pub patience: Duration,
    /// Time to say who one is after connecting
    pub hello: Duration,
    /// A connection from which nothing is heard for this long is closed
    pub silence: Duration,
    /// A message that could not be delivered for this long ends the connection
    pub delivery: Duration,
    /// How long one HTTP request waits for messages
    pub poll: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 1000,
            for_one_address: 32,
            requests: 20,
            message: 32 * 1024,
            waiting: 128,
            waiting_bytes: 1024 * 1024,
            all_bytes: 128 * 1024 * 1024,
            messages: 100,
            bytes: 1024 * 1024,
            browsers: 16,
            room: Duration::from_secs(5 * 60),
            patience: Duration::from_secs(5),
            hello: Duration::from_secs(10),
            silence: Duration::from_secs(75),
            delivery: Duration::from_secs(20),
            poll: Duration::from_secs(25),
        }
    }
}

/// Fills at a steady speed and never holds more than `most`.
#[derive(Debug)]
pub struct Bucket {
    left: f64,
    most: f64,
    speed: f64,
    last: Instant,
}

impl Bucket {
    pub fn new(speed: u32, most: u32, now: Instant) -> Self {
        Self {
            left: f64::from(most),
            most: f64::from(most),
            speed: f64::from(speed),
            last: now,
        }
    }

    /// Take `n` out, or tell how long to wait for it.
    pub fn take(&mut self, n: usize, now: Instant) -> Result<(), Duration> {
        let passed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = self.last.max(now);
        self.left = (self.left + passed * self.speed).min(self.most);
        // Something larger than the bucket passes when it is full.
        let n = (n as f64).min(self.most);
        if self.left >= n {
            self.left -= n;
            return Ok(());
        }
        Err(Duration::from_secs_f64((n - self.left) / self.speed))
    }

    fn is_full(&self, now: Instant) -> bool {
        let passed = now.saturating_duration_since(self.last).as_secs_f64();
        self.left + passed * self.speed >= self.most
    }
}

struct Guest {
    open: usize,
    requests: Bucket,
}

/// Counts per address, in memory only and forgotten when unused.
pub struct Guests {
    all: Mutex<HashMap<IpAddr, Guest>>,
    limits: Limits,
}

/// One open connection of a guest
pub struct Place(Arc<Guests>, IpAddr);

impl Guests {
    pub fn new(limits: Limits) -> Arc<Self> {
        Arc::new(Self {
            all: Mutex::default(),
            limits,
        })
    }

    fn with<T>(&self, address: IpAddr, now: Instant, work: impl FnOnce(&mut Guest) -> T) -> T {
        let mut all = self.all.lock().unwrap();
        if all.len() > 10_000 {
            all.retain(|_, g| g.open > 0 || !g.requests.is_full(now));
        }
        let speed = self.limits.requests;
        work(all.entry(group(address)).or_insert_with(|| Guest {
            open: 0,
            requests: Bucket::new(speed, speed * 10, now),
        }))
    }

    pub fn request(&self, address: IpAddr) -> bool {
        let now = Instant::now();
        self.with(address, now, |g| g.requests.take(1, now).is_ok())
    }

    pub fn enter(self: &Arc<Self>, address: IpAddr) -> Option<Place> {
        let most = self.limits.for_one_address;
        self.with(address, Instant::now(), |g| {
            (g.open < most).then(|| g.open += 1)
        })?;
        Some(Place(self.clone(), address))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.with(self.1, Instant::now(), |g| g.open -= 1);
    }
}

/// One home usually has a whole block of the long addresses.
fn group(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(a) => {
            let s = a.segments();
            IpAddr::from([s[0], s[1], s[2], s[3], 0, 0, 0, 0])
        }
        short => short,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_limits_and_recovers() {
        let start = Instant::now();
        let mut b = Bucket::new(10, 20, start);
        assert_eq!((0..100).filter(|_| b.take(1, start).is_ok()).count(), 20);
        assert_eq!(b.take(5, start), Err(Duration::from_millis(500)));
        assert!(b.take(5, start + Duration::from_millis(501)).is_ok());
        assert!(b.take(1000, start + Duration::from_secs(9)).is_ok());
        assert!(b.take(1, start + Duration::from_secs(9)).is_err());
    }

    #[test]
    fn one_address_has_its_own_limits_and_leaves_no_trace() {
        let limits = Limits {
            for_one_address: 2,
            requests: 1,
            ..Default::default()
        };
        let guests = Guests::new(limits);
        let one: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let same_home = "2001:db8:1:2::9".parse().unwrap();
        let other = "2001:db8:1:3::1".parse().unwrap();
        let places = (guests.enter(one).unwrap(), guests.enter(same_home).unwrap());
        assert!(guests.enter(one).is_none());
        assert!(guests.enter(other).is_some());
        drop(places);
        assert!(guests.enter(one).is_some());
        assert_eq!((0..50).filter(|_| guests.request(one)).count(), 10);
        assert!(guests.request(other));
        for n in 0..20_000_u32 {
            guests.with(IpAddr::from(n.to_be_bytes()), Instant::now(), |_| ());
        }
        assert!(guests.all.lock().unwrap().len() <= 10_001);
    }
}
