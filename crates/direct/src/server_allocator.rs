// Keep room allocations together and let Linux back them with transparent
// huge pages when available. Only the server and its test host opt in.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
