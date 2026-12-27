#[test]
fn visible() {
    assert_eq!(fizz(15), "FizzBuzz");
}

#[test]
fn hidden() {
    assert_eq!(fizz(45), "FizzBuzz");
    assert_eq!(fizz(9), "Fizz");
    assert_eq!(fizz(10), "Buzz");
    assert_eq!(fizz(7), "7");
}
