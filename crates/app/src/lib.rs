//! The notes app as the Port serves it. `web::handle` takes a request through
//! the same layers a client of the Reference passes through at :3002.

pub mod accounts;
pub mod active_storage;
pub mod analysis;
pub mod api_more;
pub mod api_write;
pub mod attachments;
pub mod controllers;
pub mod direct_uploads;
pub mod embedding;
pub mod gzip;
pub mod html;
pub mod jobs;
pub mod log;
pub mod marcel;
pub mod marcel_tables;
pub mod mime;
pub mod multipart;
pub mod note_write;
pub mod notes_html;
pub mod operator;
pub mod other_html;
pub mod pages;
pub mod pagy;
pub mod params;
pub mod rack_mime;
pub mod server;
pub mod session;
pub mod state;
pub mod static_files;
pub mod uploads;
pub mod views;
pub mod web;
pub mod zip;
