#[cfg(target_os = "linux")]
#[path = "../server_allocator.rs"]
mod server_allocator;

fn main() -> openkart_direct::transport::Outcome<()> {
    openkart_direct::room::server()
}
