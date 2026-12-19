//! The example in the README: one generic function called with five types,
//! and a generic sort used with two element types.

#[inline(never)]
fn describe<T: std::fmt::Debug>(items: &[T]) -> String {
    let mut out = String::new();
    for item in std::hint::black_box(items) {
        out.push_str(&format!("{item:?};"));
    }
    out
}

#[inline(never)]
fn sorted<T: Ord + Clone>(items: &[T]) -> Vec<T> {
    let mut v = std::hint::black_box(items).to_vec();
    v.sort();
    v
}

fn main() {
    let mut total = 0;
    total += describe(&[1u8, 2]).len();
    total += describe(&[1u32, 2]).len();
    total += describe(&[1.5f64]).len();
    total += describe(&["a", "b"]).len();
    total += describe(&[(1u8, 'x')]).len();
    total += sorted(&[3u16, 1, 2]).len();
    total += sorted(&["b".to_owned(), "a".to_owned()]).len();
    println!("{total}");
}
