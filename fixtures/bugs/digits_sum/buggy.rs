/// Sum of the decimal digits.
pub fn digit_sum(mut n: u64) -> u64 {
    let mut total = 0;
    while n >= 10 {
        total += n % 10;
        n /= 10;
    }
    total
}
