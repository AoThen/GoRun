//! 配置导出/导入（F8）：Settings 菜单 → 导出配置 / 导入配置。
//! 导出用存储的 RawFile 序列化（与落盘同格式）；
//! 导入整体替换数据与偏好设置，但保留语言/跟随鼠标/自动隐藏等会话偏好。

use std::cell::RefCell;
use std::rc::Rc;

use crate::app_state::AppState;
use crate::MainWindow;

/// 导入配置时保留的会话偏好键（语言/跟随鼠标/自动隐藏/低驻留/全屏勿扰）。
/// 这些属于当前会话运行状态，不应被导入文件整体覆盖。
const SESSION_PREF_KEYS: [&str; 5] = [
    "language",
    "follow_mouse",
    "auto_hide",
    "low_resident",
    crate::fullscreen_dnd::DND_KEY,
];

pub(crate) fn session_pref_keys() -> &'static [&'static str] {
    &SESSION_PREF_KEYS
}

/// 导入后的 extra_config 解析：**采纳导入文件偏好**（导出→导入往返自等），
/// 但做三处本机化修正——
/// 1) 覆盖本机会话偏好（语言/跟随鼠标/自动隐藏/低驻留/全屏勿扰，属当前会话
///    运行状态，不应被导入文件覆盖）；
/// 2) 丢弃本机窗口状态键（windowMaximized，与窗口几何整体替换语义一致，
///    保留文档化的"随几何重置"行为）；
/// 3) 背景图为**本机绝对路径**：导入文件里的路径在本机不存在则清空（防死路径
///    残留与导出后迁移机型的误显示）。
///
/// 纯逻辑，可单测。`current` 为导入前本机 extra_config，`imported` 为导入文件。
pub(crate) fn resolve_import_extra_config(
    current: &std::collections::HashMap<String, String>,
    imported: &std::collections::HashMap<String, String>,
) -> std::collections::HashMap<String, String> {
    let mut merged = imported.clone();
    for k in session_pref_keys() {
        if let Some(v) = current.get(*k) {
            merged.insert((*k).to_string(), v.clone());
        }
    }
    merged.remove(crate::geometry::WINDOW_MAXIMIZED_KEY);
    if let Some(bg) = merged.get("background_image") {
        if !std::path::Path::new(bg).exists() {
            log::warn!("Imported background image missing on this machine, cleared: {}", bg);
            merged.remove("background_image");
        }
    }
    merged
}

/// 应用全局热键：注销旧键 → 注册新键；失败时回滚重注册旧键（P1-7）。
/// 成功写配置并落盘，失败将配置回滚为旧键，保证"配置值 = 实际注册值"。
/// 供改键流程（wire_handler input_dialog）与导入配置（import_config_apply）共用。
/// 返回是否成功注册；失败时调用方负责 UI 提示（Tip_HotkeyRegisterFail）。
/// `old_hk` 为回滚目标旧键：由调用方在替换配置前捕获传入（导入路径配置已替换，
/// 内部读 state 会拿到 new_hk，必须显式传导入前旧键）。
pub fn apply_global_hotkey(
    state: &Rc<RefCell<AppState>>,
    hotkey_mgr: &Rc<RefCell<crate::hotkey::HotkeyManager>>,
    hk_tx: &Rc<RefCell<Option<std::sync::mpsc::Sender<()>>>>,
    new_hk: &str,
    old_hk: &str,
) -> bool {
    // 重注册需保留 notifier：unregister 后复用原 Sender 重新 spawn pump
    let ok = {
        let mut mgr = hotkey_mgr.borrow_mut();
        if !mgr.unregister() {
            log::warn!("Hotkey unregister failed, attempting re-register anyway");
        }
        match hk_tx.borrow().clone() {
            Some(tx) => mgr.register_with_notifier(new_hk, tx),
            None => false,
        }
    };
    if ok {
        let mut s = state.borrow_mut();
        s.manager.config_mut().config.global_hotkey = new_hk.to_string();
        s.save_if_modified();
        log::info!("Global hotkey updated to: {}", new_hk);
    } else {
        // P1-7：新键注册失败 → 回滚重注册旧键，避免热键静默失效
        let rollback_ok = {
            let mut mgr = hotkey_mgr.borrow_mut();
            if !mgr.unregister() {
                log::warn!("Hotkey unregister failed during rollback");
            }
            match hk_tx.borrow().clone() {
                Some(tx) => mgr.register_with_notifier(old_hk, tx),
                None => false,
            }
        };
        if !rollback_ok {
            log::error!("Hotkey rollback failed, old hotkey lost: {}", old_hk);
        }
        log::warn!("Hotkey re-registration failed for: {}", new_hk);
    }
    ok
}

/// Settings 菜单 → 导出配置：用户选目标文件，写当前配置 JSON。
pub fn export_config(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let loc = state.borrow().loc.clone();
    let (title, filter) = {
        let lb = loc.borrow();
        (
            lb.tr("Title_ExportConfig").to_string(),
            format!("{}\0*.json\0\0", lb.tr("STR_FilterConfig")),
        )
    };
    let Some(path) = crate::fileops::save_file_dialog(&title, &filter) else {
        return;
    };
    let st = state.borrow();
    if st.storage.export_to(&path, st.manager.config()) {
        log::info!("Exported config to {}", path);
        let msg = crate::util::tr_fill(&loc, "Status_Exported", &path);
        crate::ui_sync::show_toast(ui, msg, false);
    } else {
        log::error!("Failed to export config to {}", path);
        let msg = loc.borrow().tr("Status_ExportFailed").to_string();
        crate::ui_sync::show_toast(ui, msg, true);
    }
}

/// 导入配置第一步：选文件并预解析。解析失败时自行提示并返回 None；
/// 成功返回 (文件路径, 解析结果)，供调用方统计导入规模并弹出"覆盖确认"框，
/// 用户确认后再交 import_config_apply 执行实际替换（防误选文件静默覆盖数据）。
pub fn prepare_import(
    ui: &MainWindow,
    state: &Rc<RefCell<AppState>>,
) -> Option<(String, crate::model::AppConfig)> {
    let loc = state.borrow().loc.clone();
    let (title, filter) = {
        let lb = loc.borrow();
        (
            lb.tr("Title_ImportConfig").to_string(),
            format!("{}\0*.json\0\0", lb.tr("STR_FilterConfig")),
        )
    };
    let path = crate::fileops::browse_file_dialog(&title, &filter)?;
    let imported = match crate::storage::Storage::new(path.clone()).load() {
        Some(c) => c,
        None => {
            log::error!("Failed to parse import config: {}", path);
            let msg = loc.borrow().tr("Status_ImportFailedInvalid").to_string();
            crate::ui_sync::show_toast(ui, msg, true);
            return None;
        }
    };
    Some((path, imported))
}

/// 导入配置第二步（用户确认覆盖后调用）：整体替换数据与行为设置，
/// 保留语言/跟随鼠标/自动隐藏等会话偏好；成功后刷新侧栏与条目。
/// M3：导入保存失败回滚——将配置整体还原为导入前快照（AppConfig: Clone，
/// 含 data/config/extra_config）。`config_mut` 会置 modified，此处立即复位：
/// 磁盘内容未变，避免后续 save_if_modified 产生无意义重复写；快照至回滚
/// 之间闭包持锁，无并发修改，复位安全。
fn rollback_import_snapshot(
    manager: &mut crate::item_manager::ItemManager,
    snapshot: crate::model::AppConfig,
) {
    *manager.config_mut() = snapshot;
    manager.reset_modified();
}

/// 导入的配置若更改了全局热键，则重注册使本会话立即生效（与条目热键同步对齐）。
/// `path` 仅用于日志。
pub fn import_config_apply(
    ui: &MainWindow,
    state: &Rc<RefCell<AppState>>,
    hotkey_mgr: &Rc<RefCell<crate::hotkey::HotkeyManager>>,
    hk_tx: &Rc<RefCell<Option<std::sync::mpsc::Sender<()>>>>,
    path: &str,
    imported: crate::model::AppConfig,
) {
    let loc = state.borrow().loc.clone();
    let mut st = state.borrow_mut();
    // M3：进入替换前快照完整 AppConfig——导入在保存失败时视为整体未发生，
    // 回滚须恢复全部状态；extra_config 会经 resolve_import_extra_config
    // 修正（会话键覆盖/窗口状态丢弃/背景图死路径清空），故必须连同快照一起还原。
    let pre_import = st.manager.config().clone();
    let (old_hk, new_hk, new_current) = {
        let cfg = st.manager.config_mut();
        // B1：采纳导入文件偏好，仅本机化修正（会话键覆盖 + 窗口状态丢弃 +
        // 背景图死路径清空）；导出→导入往返不再丢 theme/icon_size/font 等。
        let keep = resolve_import_extra_config(&cfg.extra_config, &imported.extra_config);
        let old_hk = cfg.config.global_hotkey.clone();
        cfg.version = imported.version;
        cfg.data = imported.data;
        cfg.config = imported.config;
        cfg.extra_config = keep;
        // P2-8：导入源可能是外部/旧版文件——分类可能为空、条目可能指向
        // 不存在的分类：补默认分类（本地化名与启动行为一致）+ 孤儿条目
        // 归首分类；当前分类取归一化后的首个分类（分类为空时不再落 "全部条目"
        // 视图）
        let default_name = loc.borrow().tr("Default_Category").to_string();
        crate::model::ensure_default_category(&mut cfg.data, &default_name);
        crate::model::attach_orphan_items(&mut cfg.data);
        let new_current = cfg
            .data
            .categories
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        (old_hk, cfg.config.global_hotkey.clone(), new_current)
    };
    let saved = st.save_if_modified();
    drop(st);

    if !saved {
        log::error!("Failed to save imported config");
        // M3：回滚内存到导入前快照，保证内存与磁盘一致——磁盘写失败内容未变，
        // 仅回滚未落盘的导入替换（含被覆盖为过滤子集的 extra_config）。
        let mut st = state.borrow_mut();
        rollback_import_snapshot(&mut st.manager, pre_import);
        drop(st);
        let msg = loc.borrow().tr("Status_ImportFailedSave").to_string();
        crate::ui_sync::show_toast(ui, msg, true);
        return;
    }
    crate::ui_sync::refresh_categories_ui(ui, &state.borrow());
    // H-1：导入属"数据集更换"，须清空搜索态后显示首分类全量条目。
    // 否则界面按空 query 刷新为全量条目，而 run_item_at_index 仍按残留的
    // 旧 search_query 取项，索引错位可能启动错误程序（点 A 却启动 B）。
    crate::ui_sync::switch_category(ui, state, &new_current, false);
    // F8/4.1：导入后重注册条目热键（条目集整体变化）。
    // toast 单槽覆盖：失败列表非空时优先提示冲突，否则提示导入成功。
    let hotkey_failed = crate::ui_sync::sync_item_hotkeys(&state.borrow());
    if hotkey_failed.is_empty() {
        let msg = loc.borrow().tr("Status_Imported").to_string();
        crate::ui_sync::show_toast(ui, msg, false);
    } else {
        let msg = crate::util::tr_fill(&loc, "Status_HotkeyConflict", &hotkey_failed.join(", "));
        crate::ui_sync::show_toast(ui, msg, true);
    }
    // P2-2：导入的配置更改了全局热键时，重注册使本会话立即生效（条目热键已有对等同步）。
    // 注册失败已在 apply_global_hotkey 内回滚旧键，此处将配置同步回滚，保证一致。
    if new_hk != old_hk && !apply_global_hotkey(state, hotkey_mgr, hk_tx, &new_hk, &old_hk) {
        let mut st = state.borrow_mut();
        st.manager.config_mut().config.global_hotkey = old_hk.clone();
        st.save_if_modified();
        let msg = loc.borrow().tr("Tip_HotkeyRegisterFail").to_string();
        crate::ui_sync::show_toast(ui, msg, true);
    }
    log::info!("Imported config from {}", path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn hm(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn test_session_pref_keys_complete() {
        let keys = session_pref_keys();
        assert_eq!(keys.len(), 5);
        assert!(keys.contains(&"language"));
        assert!(keys.contains(&"follow_mouse"));
        assert!(keys.contains(&"auto_hide"));
        assert!(keys.contains(&"low_resident"));
        assert!(keys.contains(&"fullscreen_dnd"));
    }

    #[test]
    fn test_resolve_adopts_imported_prefs_roundtrip() {
        // B1：导入采纳导入文件偏好（theme/icon_size/font 等不再被丢弃）——
        // 导出（写全量 extra_config）→ 导入往返自等（会话键除外）。
        let imported = hm(&[
            ("theme", "dark"),
            ("icon_size", "64"),
            ("font_size", "2"),
            ("sort_by_usage", "1"),
            ("log_level", "debug"),
        ]);
        let current = hm(&[("follow_mouse", "0")]);
        let merged = resolve_import_extra_config(&current, &imported);
        assert_eq!(merged.get("theme").unwrap(), "dark");
        assert_eq!(merged.get("icon_size").unwrap(), "64");
        assert_eq!(merged.get("font_size").unwrap(), "2");
        assert_eq!(merged.get("sort_by_usage").unwrap(), "1");
        assert_eq!(merged.get("log_level").unwrap(), "debug");
    }

    #[test]
    fn test_resolve_overlays_current_session_prefs() {
        // 会话偏好（语言/跟随鼠标/自动隐藏/低驻留/全屏勿扰）覆盖导入文件值
        let imported = hm(&[("follow_mouse", "1"), ("auto_hide", "1")]);
        let current = hm(&[("follow_mouse", "0"), ("low_resident", "1")]);
        let merged = resolve_import_extra_config(&current, &imported);
        assert_eq!(merged.get("follow_mouse").unwrap(), "0", "本机会话值应覆盖导入");
        assert_eq!(merged.get("auto_hide").unwrap(), "1", "导入非会话键保留");
        assert_eq!(merged.get("low_resident").unwrap(), "1");
    }

    #[test]
    fn test_resolve_drops_window_maximized() {
        // windowMaximized 为本机窗口状态，导入时随几何一致丢弃
        let imported = hm(&[("windowMaximized", "1"), ("theme", "dark")]);
        let merged = resolve_import_extra_config(&HashMap::new(), &imported);
        assert!(!merged.contains_key("windowMaximized"));
        assert_eq!(merged.get("theme").unwrap(), "dark");
    }

    #[test]
    fn test_resolve_clears_missing_background_image() {
        // 背景图为本机绝对路径：导入文件路径不存在则清空
        let missing = hm(&[("background_image", "Z:/nonexistent/bg.png")]);
        let merged = resolve_import_extra_config(&HashMap::new(), &missing);
        assert!(!merged.contains_key("background_image"));
        // 存在的路径保留
        let existing_path = std::env::temp_dir().join("gorun_bg_probe.png");
        std::fs::write(&existing_path, b"x").unwrap();
        let ok_path = existing_path.to_string_lossy().to_string();
        let existing = hm(&[("background_image", &ok_path)]);
        let merged = resolve_import_extra_config(&HashMap::new(), &existing);
        assert_eq!(merged.get("background_image").unwrap(), &ok_path);
        let _ = std::fs::remove_file(&existing_path);
    }

    #[test]
    fn test_resolve_empty_imported_keeps_session_only() {
        let current = hm(&[("follow_mouse", "0"), ("theme", "dark")]);
        let merged = resolve_import_extra_config(&current, &HashMap::new());
        assert_eq!(merged.get("follow_mouse").unwrap(), "0");
        assert!(!merged.contains_key("theme"));
    }

    /// 构造最小 AppState（1 空分类；storage 指向独立临时文件），供热键测试用。
    fn make_hotkey_state() -> Rc<RefCell<AppState>> {
        use crate::icon_cache::IconCache;
        use crate::item_manager::ItemManager;
        use crate::model::{AppConfig, AppData, Category, Config};
        use crate::storage::Storage;
        let app_config = AppConfig {
            version: "test".into(),
            data: AppData {
                categories: vec![Category {
                    id: "cat_1".into(),
                    name: "P".into(),
                    ..Default::default()
                }],
                items: vec![],
            },
            config: Config {
                global_hotkey: "Ctrl+/".into(),
                ..Default::default()
            },
            extra_config: Default::default(),
        };
        Rc::new(RefCell::new(AppState {
            manager: ItemManager::new(app_config),
            storage: Storage::new(
                std::env::temp_dir()
                    .join(format!("gorun_cfgio_{}.json", std::process::id()))
                    .to_string_lossy()
                    .to_string(),
            ),
            icon_cache: IconCache::new(),
            current_category_id: "cat_1".into(),
            search_query: String::new(),
            edit_dialog: None,
            loc: Rc::new(RefCell::new(crate::localization::Localization::new("zh-CN"))),
            save_fail_notified: false,
            pending_icon_paths: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            icon_extract_attempted: std::sync::Mutex::new(std::collections::HashSet::new()),
            icon_custom_decode_failed: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
            drop_handler: None,
            geometry_dirty: false,
            last_geometry_change: None,
            run_count_dirty: false,
            soft_dirty: false,
            last_soft_change: None,
            pending_run_results: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            item_hotkey_mgr: Rc::new(RefCell::new(crate::hotkey::ItemHotkeyManager::new())),
            rendered_items: RefCell::new(Vec::new()),
            rendered_query: RefCell::new(String::new()),
            item_hotkey_tx: {
                let (tx, _rx) = std::sync::mpsc::channel::<String>();
                tx
            },
            low_resident: Rc::new(std::cell::Cell::new(false)),
            auto_hide_flag: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }))
    }

    #[test]
    fn test_apply_global_hotkey_no_channel_fails_and_keeps_old() {
        // hk_tx=None：注册通知通道不可用 → 新键注册失败 → 回滚，配置保持旧键
        let state = make_hotkey_state();
        let hk_mgr = Rc::new(RefCell::new(crate::hotkey::HotkeyManager::new()));
        let hk_tx: Rc<RefCell<Option<std::sync::mpsc::Sender<()>>>> = Rc::new(RefCell::new(None));
        let ok = apply_global_hotkey(&state, &hk_mgr, &hk_tx, "Ctrl+Shift+G", "Ctrl+/");
        assert!(!ok, "注册通道不可用时应返回失败");
        assert_eq!(
            state.borrow().manager.config().config.global_hotkey,
            "Ctrl+/",
            "失败后配置应保持旧键"
        );
    }

    #[test]
    fn test_apply_global_hotkey_invalid_key_rolls_back() {
        // 非法键字符串：任何平台均解析/注册失败 → 回滚旧键
        let state = make_hotkey_state();
        let hk_mgr = Rc::new(RefCell::new(crate::hotkey::HotkeyManager::new()));
        let (tx, _rx) = std::sync::mpsc::channel::<()>();
        let hk_tx: Rc<RefCell<Option<std::sync::mpsc::Sender<()>>>> =
            Rc::new(RefCell::new(Some(tx)));
        let ok = apply_global_hotkey(&state, &hk_mgr, &hk_tx, "NotAHotkey", "Ctrl+/");
        assert!(!ok, "非法热键应注册失败");
        assert_eq!(
            state.borrow().manager.config().config.global_hotkey,
            "Ctrl+/",
            "失败后配置应回滚为旧键"
        );
    }

    /// M3：导入保存失败回滚须完整恢复导入前状态，含 extra_config 非会话偏好
    ///（theme/icon_size 等——导入路径会以"仅会话偏好"子集覆盖 extra_config）。
    #[test]
    fn test_rollback_import_snapshot_restores_full_config() {
        use crate::item_manager::ItemManager;
        use crate::model::{AppConfig, Category, Item};
        let mut pre = AppConfig::default();
        pre.extra_config.insert("theme".to_string(), "dark".to_string());
        pre.extra_config.insert("follow_mouse".to_string(), "1".to_string());
        pre.data.categories.push(Category::default());
        pre.data.items.push(Item::default());
        let mut m = ItemManager::new(pre.clone());
        // 模拟导入替换后的内存状态（数据/配置整体换掉，extra_config 仅存会话偏好）
        *m.config_mut() = AppConfig::default();
        assert_ne!(m.config().extra_config, pre.extra_config);
        // 保存失败 → 回滚
        rollback_import_snapshot(&mut m, pre.clone());
        assert_eq!(
            m.config().extra_config, pre.extra_config,
            "回滚须完整恢复 extra_config（含非会话偏好）"
        );
        assert_eq!(m.config().data.categories.len(), pre.data.categories.len());
        assert_eq!(m.config().data.items.len(), pre.data.items.len());
        assert!(!m.is_modified(), "回滚后不应残留 modified 标记");
    }
}
