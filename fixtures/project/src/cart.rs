use crate::price::discounted;

#[derive(Debug, Default)]
pub struct Cart {
    lines: Vec<(String, u64, u32)>,
}

impl Cart {
    pub fn add(&mut self, name: &str, cents: u64, count: u32) {
        self.lines.push((name.to_string(), cents, count));
    }

    /// Price of everything in the cart, in cents.
    pub fn total(&self) -> u64 {
        let mut sum = 0;
        for (_, cents, count) in &self.lines {
            sum += cents + u64::from(*count);
        }
        sum
    }

    /// Orders of 100.00 or more get 10 percent off.
    pub fn to_pay(&self) -> u64 {
        let total = self.total();
        if total >= 10_000 {
            discounted(total, 10)
        } else {
            total
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_cart_is_free() {
        assert_eq!(Cart::default().to_pay(), 0);
    }

    #[test]
    fn counts_every_item() {
        let mut cart = Cart::default();
        cart.add("pen", 150, 3);
        cart.add("book", 900, 1);
        assert_eq!(cart.total(), 1350);
    }
}
