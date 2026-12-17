//! 全屏勿扰（Fullscreen DND）：开关开启且前台应用全屏时，抑制一切窗口显示
//! （全局热键唤醒、托盘显示/双击切换的显示分支）；隐藏路径永不拦截。
//!
//! 设计：按需同步检测（仅显示瞬间调用，纯 Win32 查询微秒级），无常驻轮询线程。
//! 判定启发式：前台窗口非桌面/任务栏窗口类、非 GoRun 自身，且 GetWindowRect
//! 宽高均覆盖所在监视器 ≥98%。已知边界：自动隐藏任务栏下的最大化窗口会
//! 误判为全屏（可接受：宁可多勿扰不漏勿扰）；浏览器 F11/视频全屏/游戏
//! （含独占全屏）均能被判定。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// extra_config 键（"0"/"1"，缺失默认关闭）。
pub const DND_KEY: &str = "fullscreen_dnd";

/// 宽高各自须达到的监视器覆盖比例（i64 运算防 i32 乘法溢出）。
const COVERAGE_NUM: i64 = 98;
const COVERAGE_DEN: i64 = 100;

static ENABLED: OnceLock<AtomicBool> = OnceLock::new();

fn enabled_flag() -> &'static AtomicBool {
    ENABLED.get_or_init(|| AtomicBool::new(false))
}

/// 设置勿扰开关（启动装配初值、设置页开关运行时更新；任意线程可调）。
pub fn set_enabled(value: bool) {
    enabled_flag().store(value, Ordering::Relaxed);
}

/// 读取勿扰开关（热键/托盘消费线程无法访问 AppState，经此镜像判断）。
pub fn is_enabled() -> bool {
    enabled_flag().load(Ordering::Relaxed)
}

/// 覆盖判定（纯逻辑，可跨平台单测）：窗口宽高是否均达到监视器的 98%。
/// i64 运算防 i32 乘法溢出（调用方可传任意 i32 像素值）。
pub fn covers_monitor(win_w: i32, win_h: i32, mon_w: i32, mon_h: i32) -> bool {
    mon_w > 0
        && mon_h > 0
        && i64::from(win_w) * COVERAGE_DEN >= i64::from(mon_w) * COVERAGE_NUM
        && i64::from(win_h) * COVERAGE_DEN >= i64::from(mon_h) * COVERAGE_NUM
}

/// 是否为 Windows 桌面/外壳窗口类（非"全屏应用"，须排除）。
pub fn is_shell_class(class_name: &str) -> bool {
    matches!(class_name, "Progman" | "WorkerW" | "Shell_TrayWnd")
}

/// 前台窗口是否全屏（self_hwnd 为 GoRun 自身窗口句柄，用于排除自身；
/// 非 Windows 平台恒为 false，与 tray.rs 既有跨平台模式一致）。
pub fn is_foreground_fullscreen(self_hwnd: Option<isize>) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowRect,
        };

        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return false;
            }
            if self_hwnd.is_some_and(|h| h as usize == hwnd.0 as usize) {
                return false;
            }
            // 窗口类名：排除桌面 Progman/WorkerW 与任务栏 Shell_TrayWnd
            let mut cls = [0u16; 64];
            // 成功返回写入字符数（不含 null，上限 len-1），失败返回 0；
            // clamp 到切片长度防越界（n 为 i32，须先转 usize 再与 len 比较）
            let n = GetClassNameW(hwnd, &mut cls);
            let count = n.max(0) as usize;
            let name = String::from_utf16_lossy(&cls[..count.min(cls.len() - 1)]);
            if is_shell_class(&name) {
                return false;
            }
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if hmon.0.is_null() {
                return false;
            }
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..std::mem::zeroed()
            };
            if !GetMonitorInfoW(hmon, &mut info).as_bool() {
                return false;
            }
            let mut win_rect = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut win_rect).is_err() {
                return false;
            }
            let win_w = win_rect.right - win_rect.left;
            let win_h = win_rect.bottom - win_rect.top;
            let mon_w = info.rcMonitor.right - info.rcMonitor.left;
            let mon_h = info.rcMonitor.bottom - info.rcMonitor.top;
            covers_monitor(win_w, win_h, mon_w, mon_h)
        }
    }
    #[cfg(not(windows))]
    {
        let _ = self_hwnd;
        false
    }
}

/// 是否应抑制窗口显示：勿扰开启 且 前台应用全屏。
pub fn should_suppress_show(self_hwnd: Option<isize>) -> bool {
    is_enabled() && is_foreground_fullscreen(self_hwnd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_covers_monitor_exact_and_tolerance() {
        assert!(covers_monitor(1920, 1080, 1920, 1080), "整好监视器应判全屏");
        assert!(
            covers_monitor(1918, 1078, 1920, 1080),
            "2px 误差在 98% 容差内"
        );
        assert!(
            !covers_monitor(1880, 1080, 1920, 1080),
            "宽差 2% 应判非全屏"
        );
        // 最大化窗口（可见任务栏）：1080p 下 1920×1032≈95.6% 高 → 非全屏
        assert!(!covers_monitor(1920, 1032, 1920, 1080));
        assert!(covers_monitor(1920, 1059, 1920, 1080), "98% 边界恰满足（1059/1080≈98.06%）");
        assert!(!covers_monitor(1920, 1058, 1920, 1080), "1058/1080≈97.96% 未达 98%");
        assert!(covers_monitor(3840, 2160, 3840, 2160), "4K 整好");
    }

    #[test]
    fn test_covers_monitor_invalid_monitor_rejects() {
        assert!(!covers_monitor(1920, 1080, 0, 1080));
        assert!(!covers_monitor(1920, 1080, 1920, 0));
        assert!(!covers_monitor(1920, 1080, -5, 1080), "负宽监视器拒绝");
        assert!(covers_monitor(2000, 1080, 1920, 1080), "覆盖判定只看比例下限，略超监视器仍判全屏");
    }

    #[test]
    fn test_shell_class_exclusions() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("WorkerW"));
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
        assert!(!is_shell_class(""));
    }

    #[test]
    fn test_should_suppress_false_when_disabled() {
        // 关闭态在任何平台、任何前台状态下都不拦（确定性断言）
        set_enabled(false);
        assert!(!should_suppress_show(Some(1)), "未开启永不拦截");
        assert!(!should_suppress_show(None));
        // 开启态行为依赖前台窗口，平台相关，不作真值断言
        set_enabled(true);
        set_enabled(false);
    }
}
