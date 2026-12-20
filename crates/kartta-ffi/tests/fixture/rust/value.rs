pub struct Reading {
    pub value: u32,
}

pub fn value() -> u32 {
    1
}

pub fn read(reading: &Reading) -> u32 {
    reading.value
}
