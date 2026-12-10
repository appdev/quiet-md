//! 轻羽云同步（`vault-v2/` 互通版）：
//! - 账号认证、套餐/用量查询与激活码兑换（`/api/client/v1/`）
//! - 端到端加密（`qingyu-key.json` v1/v2 + AES-256-GCM + FastCDC）
//! - 存储协议 v2（临时只读 STS + 预签名上传 + 服务端删除）
//! - 本地文件夹 ↔ 轻羽 `vault-v2/` 双向增量同步（Markdown 与图片互通）
//! - 启动期文件访问权限探测与轻羽笔记目录发现

#[cfg(not(target_family = "wasm"))]
pub mod api;
#[cfg(not(target_family = "wasm"))]
pub mod crypto;
pub mod model;
#[cfg(not(target_family = "wasm"))]
pub mod protocol;
#[cfg(not(target_family = "wasm"))]
pub mod s3;
#[cfg(not(target_family = "wasm"))]
pub mod share;
#[cfg(not(target_family = "wasm"))]
pub mod share_import;
#[cfg(not(target_family = "wasm"))]
pub mod sync;

#[cfg(not(target_family = "wasm"))]
use std::fs;
#[cfg(not(target_family = "wasm"))]
use std::io;
#[cfg(not(target_family = "wasm"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
const QINGYU_APP_IDENTIFIER: &str = "com.apkdv.qingyu.editor";

/// 定位轻羽本地笔记目录：
/// 1. 优先读取轻羽客户端保存的 `library-location.json`；
/// 2. 否则使用系统文稿目录下的 `QingYu`（如 `~/Documents/QingYu`）。
#[cfg(not(target_family = "wasm"))]
pub fn default_library_directory() -> Option<PathBuf> {
    if let Some(cfg_dir) = dirs::config_dir() {
        let loc = cfg_dir.join(QINGYU_APP_IDENTIFIER).join("library-location.json");
        if let Ok(bytes) = fs::read(&loc)
            && let Ok(path) = serde_json::from_slice::<PathBuf>(&bytes)
            && !path.as_os_str().is_empty()
        {
            return Some(path);
        }
    }
    dirs::document_dir().map(|docs| docs.join("QingYu"))
}

/// 从目标目录向上回溯到第一个已存在的父目录并调用 `read_dir`：
/// 在 macOS 上会主动触发系统的「文稿 / 文件夹访问权限」弹窗并等待用户响应，
/// 避免在未获得权限前直接创建目录或写入索引。
#[cfg(not(target_family = "wasm"))]
pub fn read_library_directory(root: &Path) -> io::Result<()> {
    let mut path = root;
    loop {
        match fs::read_dir(path) {
            Ok(_) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                path = path.parent().ok_or(err)?;
            }
            Err(err) => return Err(err),
        }
    }
}

/// 在后台线程中探测目录访问权限（macOS 等待系统弹窗不设短超时，其余平台设超时保护）。
#[cfg(not(target_family = "wasm"))]
pub fn check_directory_access(
    root: PathBuf,
    timeout: Option<Duration>,
    probe: impl FnOnce(&Path) -> io::Result<()> + Send + 'static,
) -> Result<(), String> {
    let result = if let Some(timeout) = timeout {
        let (tx, rx) = std::sync::mpsc::channel();
        let path = root.clone();
        std::thread::Builder::new()
            .name("library-access".into())
            .spawn(move || {
                let _ = tx.send(probe(&path));
            })
            .map_err(|e| e.to_string())?;
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err(format!(
                    "读取笔记目录超时：{}。请检查系统的文件夹访问提示，完成后重新打开或在侧栏添加文件夹。",
                    root.display()
                ));
            }
            Err(e) => return Err(e.to_string()),
        }
    } else {
        probe(&root)
    };
    result.map_err(|reason| {
        format!(
            "无法读取笔记目录 {}：{}。请在系统隐私设置中授予文件夹访问权限，或在侧栏选择其他笔记文件夹。",
            root.display(),
            reason
        )
    })
}

/// 应用启动时主动申请并校验笔记目录的文件访问权限。
#[cfg(not(target_family = "wasm"))]
pub fn probe_startup_access(root: &Path) -> Result<(), String> {
    let timeout = (!cfg!(target_os = "macos")).then_some(Duration::from_secs(10));
    check_directory_access(root.to_path_buf(), timeout, read_library_directory)
}

pub fn qr(text: &str) -> Vec<Vec<bool>> {
    let Ok(c) = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M) else { return vec![] };
    let w = c.width();
    let dark = c.to_colors();
    (0..w).map(|y| (0..w).map(|x| dark[y * w + x] == qrcode::Color::Dark).collect()).collect()
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn read_library_directory_probes_existing_or_parent() {
        let base = std::env::temp_dir().join(format!("qingyu-probe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&base).unwrap();
        assert!(read_library_directory(&base).is_ok());
        assert!(read_library_directory(&base.join("nonexistent/child")).is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn check_directory_access_reports_timeout_and_permission_error() {
        let root = PathBuf::from("/tmp/qingyu-probe-test");
        let err = check_directory_access(
            root.clone(),
            Some(Duration::from_millis(30)),
            |_| {
                std::thread::sleep(Duration::from_millis(200));
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.contains("超时"));

        let err2 = check_directory_access(root, None, |_| {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        })
        .unwrap_err();
        assert!(err2.contains("无法读取笔记目录"));
    }
}
