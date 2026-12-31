pub mod study;
pub mod disk;
pub mod writer;
pub mod attachments;
pub mod json;
pub mod text;
pub mod url;
pub use json::{Value as J, loads, compact};
#[macro_export]
macro_rules! obj {
    ($($k:expr=>$v:expr),*$(,)?)=>{$crate::json::object([$(($k,$crate::J::from($v))),*])}
}
pub fn sha(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256,
                        b).as_ref().iter().map(|v| format!("{v:02x}")).collect()
}
pub mod vault;
pub mod settings;
pub mod config;
pub mod vendor;
pub mod drawing;
pub mod lzstring;
pub mod md;
pub mod render;
use std::{
    io::{self, Read},
    sync::{Arc, atomic::Ordering},
};
pub mod wire;
pub mod http;

pub mod calendar;
pub mod index;
pub mod pattern;
pub mod canvas;pub mod ink;
pub mod concepts;
pub mod search;
pub mod rename;
pub mod reading;
pub mod format;
pub mod preferences;
pub mod board;
pub mod transcripts;

pub mod slides;

pub mod ocr;

pub mod garble;

pub mod diagram;
pub mod outbound;
pub mod provider;
pub mod ask;
pub mod audit;
pub mod ai;
pub mod mcp;
pub mod shutdown;
