//! Checks for `fixtures/project` that the worker is never shown.

use shop::cart::Cart;

#[test]
fn large_orders_get_the_discount() {
    let mut cart = Cart::default();
    cart.add("lamp", 6_000, 2);
    assert_eq!(cart.to_pay(), 10_800);
}

#[test]
fn zero_items_cost_nothing() {
    let mut cart = Cart::default();
    cart.add("lamp", 6_000, 0);
    assert_eq!(cart.to_pay(), 0);
}
