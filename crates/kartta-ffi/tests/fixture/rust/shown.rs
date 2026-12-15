pub trait Shown {
    fn shown(&self) -> u32;
}

impl<T: Copy> Shown for T {
    fn shown(&self) -> u32 {
        1
    }
}

pub fn twice(value: u32) -> u32 {
    fn double(x: u32) -> u32 {
        x * 2
    }
    double(value)
}
