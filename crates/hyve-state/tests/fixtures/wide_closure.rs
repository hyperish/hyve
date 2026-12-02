// Built by `tests/closure_layout.rs`, which expects the build to fail: the
// witness closure captures two `u32`s, so it is twice the size of the `u32`
// it would be read from.

#[allow(dead_code)]
#[path = "../../src/callable.rs"]
mod callable;

fn main() {
    let (a, b) = (1u32, 2u32);
    let wide = move || a + b;
    // SAFETY: none; the layout check must stop the build before this runs.
    let read = unsafe { callable::reinterpret(&wide, &0u32) };
    println!("{}", read());
}
