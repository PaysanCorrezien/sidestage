pub mod inject;
pub mod input;
pub mod screen;
pub mod state;

pub type Res<T> = Result<T, String>;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
