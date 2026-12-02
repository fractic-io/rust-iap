mod data {
    pub mod datasources;
    pub mod models;
    pub mod processors;
    pub mod repositories_impl;
}
mod domain {
    pub mod entities;
    pub mod repositories;
}

// Rest of crate may access `domain` only.
pub use domain::*;
