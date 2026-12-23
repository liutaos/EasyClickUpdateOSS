#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod config;
mod manifest;
mod publisher;
mod store;
mod ui;

fn main() {
    ui::run();
}
