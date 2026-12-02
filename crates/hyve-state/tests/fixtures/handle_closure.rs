// Built and run by `tests/closure_layout.rs`, which expects it to print 42:
// the same module, built the same way, accepts a handle shaped like
// `Signal<T>` (three `u32`s, a `bool` and trailing padding).

#[allow(dead_code)]
#[path = "../../src/callable.rs"]
mod callable;

#[derive(Clone, Copy)]
struct Handle {
    index: u32,
    generation: u32,
    runtime: u32,
    shared: bool,
}

impl callable::Readable for Handle {
    type Output = u32;
    fn read_value(this: &Self) -> u32 {
        this.index + this.generation + this.runtime + u32::from(this.shared)
    }
}

fn main() {
    let handle = Handle {
        index: 40,
        generation: 1,
        runtime: 0,
        shared: true,
    };
    println!("{}", callable::callable(&handle)());
}
