#![no_main]
#![no_std]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn Sleep(ms: u32);
    fn ExitProcess(code: u32) -> !;
}
#[unsafe(no_mangle)]
pub extern "system" fn mainCRTStartup() -> ! {
    unsafe {
        Sleep(600000);
        ExitProcess(0)
    }
}
