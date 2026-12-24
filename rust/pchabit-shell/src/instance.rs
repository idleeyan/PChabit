//! 单实例：用本地端口当互斥量，第二实例把指令转给已在跑的实例后退出。
//!
//! 不引新依赖，进程死了端口自动释放。

/// 占端口当锁：返回 `None` 说明已有实例在跑。
pub(crate) fn take_single_instance() -> Option<std::net::TcpListener> {
    std::net::TcpListener::bind("127.0.0.1:18765").ok()
}

/// 第二个实例被锁挡住时：让已经在跑的那个把窗口亮出来，然后自己退出。
/// 桌面/任务栏快捷方式点一下就是这个路径，否则会「点了没反应」。
pub(crate) fn signal_existing_instance(cmd: Option<&str>) -> bool {
    use std::io::{Read, Write};
    match std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], 18765)),
        std::time::Duration::from_millis(800),
    ) {
        Ok(mut s) => {
            let _ = s.set_write_timeout(Some(std::time::Duration::from_millis(800)));
            let line = format!("{}\n", cmd.unwrap_or("SHOW").trim().to_uppercase());
            let _ = s.write_all(line.as_bytes());
            let _ = s.flush();
            // 等一句 ACK，读不到也算发出去过
            let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(800)));
            let mut buf = [0u8; 16];
            let _ = s.read(&mut buf);
            true
        }
        Err(_) => false,
    }
}
