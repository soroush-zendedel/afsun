pub mod config;
pub mod engine;
pub mod hardware;
pub mod output;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub mod devices;
