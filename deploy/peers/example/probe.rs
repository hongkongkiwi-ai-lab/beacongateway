// Run with wasm32-wasip1 to check the real Wasmtime capability boundary.
use std::{env, fs, net::TcpListener};
fn main() {
    assert!(env::vars().next().is_none());
    assert!(fs::read("/etc/hosts").is_err());
    assert!(TcpListener::bind("127.0.0.1:0").is_err());
    match fs::write("/data/probe.txt", "private") {
        Ok(()) => println!("isolated scratch"),
        Err(_) => println!("no files"),
    }
}
