/// "FizzBuzz" for multiples of 15, "Fizz" for 3, "Buzz" for 5, else the number.
pub fn fizz(n: u32) -> String {
    if n % 30 == 0 {
        "FizzBuzz".to_string()
    } else if n % 3 == 0 {
        "Fizz".to_string()
    } else if n % 5 == 0 {
        "Buzz".to_string()
    } else {
        n.to_string()
    }
}
