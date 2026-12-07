fn one() -> u8 {
    return 1;
}

#[test]
fn clippy_a3_needless_return() {
    assert_eq!(one(), 1);
}
