#![doc = include_str!("../README.md")]

#[path = "_.rs"]
mod internal;

pub use internal::hdr::*;
