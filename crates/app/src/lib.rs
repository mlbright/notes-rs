//! The notes app as the Port serves it. `web::handle` takes a request through
//! the same layers a client of the Reference passes through at :3002.

pub mod controllers;
pub mod pages;
pub mod params;
pub mod state;
pub mod web;
