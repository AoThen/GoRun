use slint::Model;
use std::rc::Rc;

use GoRun::app_state::AppState;
use GoRun::icon_cache::IconCache;
use GoRun::item_manager::ItemManager;
use GoRun::localization::Localization;
use GoRun::model::{AppConfig, AppData, Category, Config, Item, ViewType};
use GoRun::storage::Storage;
use GoRun::*;

fn init_testing_backend() {
    // 每个测试都重新初始化 testing 后端：winit 的 EventLoop 不可重建，
    // 第二个测试的 MainWindow::new() 会落到 winit 而失败（probe_test 已复现）。
    // 直接构造 TestingBackend 并 set_platform：init_no_event_loop 固定
    // mock_time=true，slint Timer 只随 mock_elapsed_time 推进，依赖真实
    // 睡眠轮询 Timer 的用例会超时；这里取 mock_time=false 走真实时钟。
    // threading 保持 false：测试框架多线程并行，平台单例绑定首个用例线程，
    // 启用代理会令其余用例报 "platform was initialized in another thread"
    // （CI #216 实测 62/67 失败）。重复初始化返回 AlreadySet 错误，忽略即可。
    #[cfg(feature = "backend-testing")]
    {
        let _ = slint::platform::set_platform(Box::new(
            i_slint_backend_testing::TestingBackend::new(
                i_slint_backend_testing::TestingBackendOptions {
                    mock_time: false,
                    threading: false,
                    ..Default::default()
                },
            ),
        ));
    }
}

fn setup_ui_with_data(categories: Vec<Category>, items: Vec<Item>) -> MainWindow {
    init_testing_backend();

    let app_config = AppConfig {
        version: "test".into(),
        data: AppData { categories, items },
        config: Config::default(),
        extra_config: Default::default(),
    };
    let manager = ItemManager::new(app_config);

    let ui = MainWindow::new().unwrap();

    let cat_models: Vec<CategoryModel> = manager
        .categories()
        .iter()
        .map(|c| CategoryModel {
            id: c.id.clone().into(),
            name: c.name.clone().into(),
            count: manager.items(&c.id).len() as i32,
        })
        .collect();
    ui.set_categories(Rc::new(slint::VecModel::from(cat_models)).into());

    let item_models: Vec<ItemModel> = manager
        .all_items()
        .iter()
        .map(|it| ItemModel {
            id: it.id.clone().into(),
            name: it.name.clone().into(),
            target: it.target.clone().into(),
            icon_path: slint::Image::default(),
            search_active: false,
        })
        .collect();
    ui.set_items(Rc::new(slint::VecModel::from(item_models)).into());

    ui
}

#[test]
fn test_main_window_initializes() {
    let _ui = setup_ui_with_data(vec![], vec![]);
    // Window title check - skipped as title() API varies by Slint version
}

#[test]
fn test_categories_rendered() {
    let categories = vec![Category {
        id: "cat_1".into(),
        name: "Programs".into(),
        ..Default::default()
    }];
    let ui = setup_ui_with_data(categories, vec![]);
    let cats = ui.get_categories();
    assert_eq!(cats.row_count(), 1);
    assert_eq!(cats.row_data(0).unwrap().name, "Programs");
}

#[test]
fn test_search_changed_callback() {
    let categories = vec![Category {
        id: "cat_1".into(),
        name: "Default".into(),
        ..Default::default()
    }];
    let items = vec![
        Item {
            id: "item_1".into(),
            name: "Notepad".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "item_2".into(),
            name: "Calculator".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
    ];
    let ui = setup_ui_with_data(categories, items);
    ui.set_search_text("Calc".into());
    ui.invoke_search_changed("Calc".into());
    assert_eq!(ui.get_search_text(), "Calc");
}

#[test]
fn test_toggle_view_callback() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_is_icon_view());
    ui.invoke_toggle_view();
    assert!(ui.get_is_icon_view());
    ui.invoke_toggle_view();
    assert!(!ui.get_is_icon_view());
}

#[test]
fn test_items_rendered() {
    let categories = vec![Category {
        id: "cat_1".into(),
        name: "Default".into(),
        ..Default::default()
    }];
    let items = vec![
        Item {
            id: "item_1".into(),
            name: "Notepad".into(),
            target: "C:\\notepad.exe".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "item_2".into(),
            name: "Calc".into(),
            target: "C:\\calc.exe".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
    ];
    let ui = setup_ui_with_data(categories, items);
    let items = ui.get_items();
    assert_eq!(items.row_count(), 2);
    assert_eq!(items.row_data(0).unwrap().name, "Notepad");
    assert_eq!(items.row_data(0).unwrap().target, "C:\\notepad.exe");
}

/// 列表模式多列（用户反馈修复）：800×600 窗口 + 160px 固定列宽应得 ≥2 列横向排列。
#[test]
fn test_list_mode_multi_columns() {
    let categories = vec![Category {
        id: "cat_1".into(),
        name: "Default".into(),
        ..Default::default()
    }];
    let items: Vec<Item> = (0..12)
        .map(|i| Item {
            id: format!("item_{}", i),
            name: format!("Item {}", i),
            target: format!("C:\\app{}.exe", i),
            category_id: "cat_1".into(),
            ..Default::default()
        })
        .collect();
    let ui = setup_ui_with_data(categories, items);
    // 列表模式为默认视图
    assert!(!ui.get_is_icon_view());
    // 800×600：扣除侧栏 180px 与内边距后，(可用宽-16)/164 应 ≥2 列
    ui.window().set_size(slint::LogicalSize::new(800.0, 600.0));
    let cols = ui.get_item_columns();
    assert!(
        cols >= 2,
        "列表模式 800x600 下应横向 ≥2 列，实际 {} 列",
        cols
    );
}

#[test]
fn test_toggle_theme_callback() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_is_dark_theme());
    ui.invoke_toggle_theme();
    assert!(ui.get_is_dark_theme());
    ui.invoke_toggle_theme();
    assert!(!ui.get_is_dark_theme());
}

#[test]
fn test_new_item_click_callback() {
    let ui = setup_ui_with_data(vec![], vec![]);
    ui.invoke_new_item_clicked();
}

#[test]
fn test_category_selected_callback() {
    let categories = vec![
        Category {
            id: "cat_1".into(),
            name: "First".into(),
            ..Default::default()
        },
        Category {
            id: "cat_2".into(),
            name: "Second".into(),
            ..Default::default()
        },
    ];
    let ui = setup_ui_with_data(categories, vec![]);
    ui.invoke_category_selected(1);
}

#[test]
fn test_file_dropped_callback() {
    let categories = vec![Category {
        id: "cat_1".into(),
        name: "Default".into(),
        ..Default::default()
    }];
    let ui = setup_ui_with_data(categories, vec![]);
    ui.invoke_file_dropped("NewApp".into(), "C:\\newapp.exe".into());
}

#[test]
fn test_multiple_categories_and_items() {
    let categories = (0..5)
        .map(|i| Category {
            id: format!("cat_{}", i),
            name: format!("Category {}", i),
            ..Default::default()
        })
        .collect();
    let items: Vec<Item> = (0..10)
        .map(|i| Item {
            id: format!("item_{}", i),
            name: format!("Item {}", i),
            target: format!("C:\\apps\\app{}.exe", i),
            category_id: format!("cat_{}", i % 5),
            ..Default::default()
        })
        .collect();

    let ui = setup_ui_with_data(categories, items);
    assert_eq!(ui.get_categories().row_count(), 5);
}

#[test]
fn test_empty_state_renders() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert_eq!(ui.get_items().row_count(), 0);
    assert_eq!(ui.get_categories().row_count(), 0);
}

// ===== UI v2 重设计（提交 9415cf0 / 199daec）新增特性覆盖 =====

/// 计数徽章：CategoryModel.count 填充为分类实际项目数（v2 侧栏行尾徽章）。
#[test]
fn test_count_badge_filled() {
    let categories = vec![
        Category {
            id: "cat_1".into(),
            name: "Programs".into(),
            ..Default::default()
        },
        Category {
            id: "cat_2".into(),
            name: "Games".into(),
            ..Default::default()
        },
    ];
    let items = vec![
        Item {
            id: "i1".into(),
            name: "Notepad".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "i2".into(),
            name: "Calc".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "i3".into(),
            name: "Minesweeper".into(),
            category_id: "cat_2".into(),
            ..Default::default()
        },
    ];
    let ui = setup_ui_with_data(categories, items);
    let cats = ui.get_categories();
    assert_eq!(cats.row_count(), 2);
    assert_eq!(cats.row_data(0).unwrap().count, 2);
    assert_eq!(cats.row_data(1).unwrap().count, 1);
}

/// Toast 属性链路：message/error/visible 可 set 可 get（v2 替代 StatusBar）。
#[test]
fn test_toast_properties() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_toast_visible());
    assert_eq!(ui.get_toast_message().as_str(), "");
    ui.set_toast_message("Exported: config.json".into());
    ui.set_toast_error(false);
    ui.set_toast_visible(true);
    assert!(ui.get_toast_visible());
    assert_eq!(ui.get_toast_message().as_str(), "Exported: config.json");
    assert!(!ui.get_toast_error());
    // 错误态
    ui.set_toast_error(true);
    assert!(ui.get_toast_error());
    ui.set_toast_visible(false);
    assert!(!ui.get_toast_visible());
}

/// 空状态副文案属性（Tip_DropToAdd 接线目标）。
#[test]
fn test_empty_hint_text_property() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert_eq!(ui.get_empty_hint_text().as_str(), "");
    ui.set_empty_hint_text("Drop files or shortcuts here to add".into());
    assert_eq!(
        ui.get_empty_hint_text().as_str(),
        "Drop files or shortcuts here to add"
    );
}

/// 右键菜单 danger 数组属性链路（v2 危险项标红）。
#[test]
fn test_context_menu_danger_property() {
    let ui = setup_ui_with_data(vec![], vec![]);
    ui.set_context_menu_items(
        Rc::new(slint::VecModel::from(vec![
            slint::SharedString::from("Edit"),
            slint::SharedString::from("Delete"),
        ]))
        .into(),
    );
    ui.set_context_menu_danger(Rc::new(slint::VecModel::from(vec![false, true])).into());
    let danger = ui.get_context_menu_danger();
    assert_eq!(danger.row_count(), 2);
    assert!(!danger.row_data(0).unwrap());
    assert!(danger.row_data(1).unwrap());
}

/// 汉堡菜单弹层属性链路（v2 单一列表 + danger 数组 + 分隔符占位）。
#[test]
fn test_menu_popup_properties() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_menu_popup_visible());
    ui.set_menu_popup_visible(true);
    assert!(ui.get_menu_popup_visible());
    let items = Rc::new(slint::VecModel::from(vec![
        slint::SharedString::from("New Item"),
        slint::SharedString::from("-"),
        slint::SharedString::from("Exit"),
    ]));
    ui.set_menu_popup_items(items.into());
    let got = ui.get_menu_popup_items();
    assert_eq!(got.row_count(), 3);
    assert_eq!(got.row_data(1).unwrap().as_str(), "-");
    ui.set_menu_popup_danger(Rc::new(slint::VecModel::from(vec![false, false, true])).into());
    let danger = ui.get_menu_popup_danger();
    assert_eq!(danger.row_count(), 3);
    assert!(danger.row_data(2).unwrap());
}

/// 汉堡菜单回调存在：invoke 不 panic（分发逻辑在 wire_handler，UI 层回调通路完整）。
#[test]
fn test_hamburger_menu_callbacks_exist() {
    // 必须走 wire 后的 UI：菜单填充逻辑在 wire_handler 的 on_hamburger_clicked
    let (ui, _state) = setup_wired_ui(vec![], vec![]);
    ui.invoke_hamburger_clicked();
    // 菜单文本与危险项数组必须平行构建（增删菜单项时二者同步变化）
    let items = ui.get_menu_popup_items();
    let danger = ui.get_menu_popup_danger();
    assert!(items.row_count() > 0, "汉堡菜单应至少有一项");
    assert_eq!(
        items.row_count(),
        danger.row_count(),
        "菜单文本与 danger 数组行数必须一致"
    );
    ui.invoke_menu_popup_selected(0);
    // 越界索引必须安全忽略（不 panic、不触发任何动作）
    ui.invoke_menu_popup_selected(23);
}

/// Ctrl+F 目标：focus-search 回调在 Toolbar 内，main_window 暴露 toolbar 实例；
/// 此处验证主窗口键盘焦点链路属性存在（search-field-focused 读写）。
#[test]
fn test_search_field_focus_property() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_search_field_focused());
    ui.set_search_field_focused(true);
    assert!(ui.get_search_field_focused());
    ui.set_search_field_focused(false);
    assert!(!ui.get_search_field_focused());
}

// ===== UI v2 行为链路补测（refresh_items_ui / show_toast / 对话框） =====

use std::cell::RefCell;
use std::sync::mpsc;

/// 构造一个可驱动 ui_sync 的 AppState（临时目录 storage，不落盘真实用户配置）。
fn setup_app_state(categories: Vec<Category>, items: Vec<Item>) -> Rc<RefCell<AppState>> {
    init_testing_backend();
    let app_config = AppConfig {
        version: "test".into(),
        data: AppData { categories, items },
        config: Config::default(),
        extra_config: Default::default(),
    };
    let manager = ItemManager::new(app_config);
    let (ihk_tx, _ihk_rx) = mpsc::channel::<String>();
    let state = Rc::new(RefCell::new(AppState {
        manager,
        storage: Storage::new(
            std::env::temp_dir()
                .join("gorun_gui_test_config.json")
                .to_string_lossy()
                .to_string(),
        ),
        icon_cache: IconCache::new(),
        current_category_id: String::new(),
        search_query: String::new(),
        edit_dialog: None,
        loc: Rc::new(RefCell::new(Localization::new("en"))),
        save_fail_notified: false,
        pending_icon_paths: std::sync::Arc::new(std::sync::Mutex::new(
            std::collections::HashMap::new(),
        )),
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
        item_hotkey_tx: ihk_tx,
        low_resident: Rc::new(std::cell::Cell::new(false)),
        auto_hide_flag: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    }));
    // 回填当前分类（先取值再借用，避免 RefCell 冲突）
    let first_id = state
        .borrow()
        .manager
        .categories()
        .first()
        .map(|c| c.id.clone());
    if let Some(first) = first_id {
        state.borrow_mut().current_category_id = first;
    }
    state
}

fn sample_data() -> (Vec<Category>, Vec<Item>) {
    let categories = vec![
        Category {
            id: "cat_1".into(),
            name: "Programs".into(),
            ..Default::default()
        },
        Category {
            id: "cat_2".into(),
            name: "Games".into(),
            ..Default::default()
        },
    ];
    let items = vec![
        Item {
            id: "i1".into(),
            name: "Notepad".into(),
            target: "C:\\notepad.exe".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "i2".into(),
            name: "Notepad++".into(),
            target: "C:\\notepadpp.exe".into(),
            category_id: "cat_1".into(),
            ..Default::default()
        },
        Item {
            id: "i3".into(),
            name: "Minesweeper".into(),
            target: "C:\\mine.exe".into(),
            category_id: "cat_2".into(),
            ..Default::default()
        },
    ];
    (categories, items)
}

/// refresh_items_ui：按分类过滤（非搜索态），search_active=false。
#[test]
fn test_refresh_items_ui_filters_by_category() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = MainWindow::new().unwrap();
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "");
    }
    let model = ui.get_items();
    assert_eq!(model.row_count(), 2, "cat_1 应含 2 个项目");
    assert_eq!(model.row_data(0).unwrap().name.as_str(), "Notepad");
    assert!(
        !model.row_data(0).unwrap().search_active,
        "非搜索态 search_active=false"
    );

    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_2", "");
    }
    let model = ui.get_items();
    assert_eq!(model.row_count(), 1, "cat_2 应含 1 个项目");
    assert_eq!(model.row_data(0).unwrap().name.as_str(), "Minesweeper");
}

/// refresh_items_ui：搜索模式跨分类命中，search_active=true；无命中为空列表。
#[test]
fn test_refresh_items_ui_search_across_categories() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = MainWindow::new().unwrap();
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "notepad");
    }
    let model = ui.get_items();
    assert_eq!(model.row_count(), 2, "搜索 notepad 应命中 2 项");
    assert!(
        model.row_data(0).unwrap().search_active,
        "搜索态 search_active=true"
    );

    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "zzz_no_match");
    }
    assert_eq!(
        ui.get_items().row_count(),
        0,
        "无命中应为空列表（空态场景）"
    );
}

/// show_toast：成功/错误文案与 error 标志正确写入（v2 替代 StatusBar 的提示链路）。
#[test]
fn test_show_toast_sets_properties() {
    let ui = setup_ui_with_data(vec![], vec![]);
    assert!(!ui.get_toast_visible());
    crate::ui_sync::show_toast(&ui, "Exported: config.json", false);
    assert!(ui.get_toast_visible());
    assert_eq!(ui.get_toast_message().as_str(), "Exported: config.json");
    assert!(!ui.get_toast_error());
    crate::ui_sync::show_toast(&ui, "Export failed", true);
    assert!(ui.get_toast_visible());
    assert_eq!(ui.get_toast_message().as_str(), "Export failed");
    assert!(ui.get_toast_error(), "错误 toast error=true");
}

/// 对话框属性链路：confirm/input/about 的 visible/title/message/text 可写可读。
#[test]
fn test_dialog_properties_roundtrip() {
    let ui = setup_ui_with_data(vec![], vec![]);
    // 确认对话框
    assert!(!ui.get_confirm_dialog_visible());
    ui.set_confirm_dialog_title("Delete Item".into());
    ui.set_confirm_dialog_message("Delete \"Notepad\"?".into());
    ui.set_confirm_dialog_visible(true);
    assert!(ui.get_confirm_dialog_visible());
    assert_eq!(ui.get_confirm_dialog_title().as_str(), "Delete Item");
    assert_eq!(
        ui.get_confirm_dialog_message().as_str(),
        "Delete \"Notepad\"?"
    );
    ui.set_confirm_dialog_visible(false);
    assert!(!ui.get_confirm_dialog_visible());
    // 输入对话框
    ui.set_input_dialog_title("New Category".into());
    ui.set_input_dialog_text("Games".into());
    ui.set_input_dialog_visible(true);
    assert!(ui.get_input_dialog_visible());
    assert_eq!(ui.get_input_dialog_text().as_str(), "Games");
    ui.set_input_dialog_visible(false);
    assert!(!ui.get_input_dialog_visible());
    // 关于对话框
    ui.set_about_dialog_visible(true);
    assert!(ui.get_about_dialog_visible());
    assert!(ui.get_about_version_text().as_str().contains("Version"));
    ui.set_about_dialog_visible(false);
    assert!(!ui.get_about_dialog_visible());
}

/// 右键菜单定位属性：context-menu-x/y/visible 可设置（geometry clamp 的落点）。
#[test]
fn test_context_menu_position_properties() {
    let ui = setup_ui_with_data(vec![], vec![]);
    ui.set_context_menu_x(120.0);
    ui.set_context_menu_y(240.0);
    assert!((ui.get_context_menu_x() - 120.0).abs() < 0.001);
    assert!((ui.get_context_menu_y() - 240.0).abs() < 0.001);
    ui.set_context_menu_visible(true);
    assert!(ui.get_context_menu_visible());
    ui.set_context_menu_visible(false);
    assert!(!ui.get_context_menu_visible());
}

/// 搜索文本与 drag-enabled 联动：drag-enabled = search-text 为空（v2 行为）。
#[test]
fn test_drag_enabled_follows_search_text() {
    let ui = setup_ui_with_data(vec![], vec![]);
    ui.set_search_text("".into());
    assert!(ui.get_drag_enabled(), "搜索为空时允许拖放");
    ui.set_search_text("calc".into());
    assert!(!ui.get_drag_enabled(), "搜索中应禁用拖放");
    ui.set_search_text("".into());
    assert!(ui.get_drag_enabled(), "清空搜索恢复拖放");
}

/// E2E：添加分类→添加项目→搜索→删除→Storage roundtrip（核心业务闭环）。
#[test]
fn test_e2e_add_search_delete_persist_roundtrip() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = MainWindow::new().unwrap();

    // 1) 添加分类 + 项目
    state.borrow_mut().manager.add_category(Category {
        name: "Tools".into(),
        ..Default::default()
    });
    let tools_id = state
        .borrow()
        .manager
        .categories()
        .last()
        .unwrap()
        .id
        .clone();
    let vscode = Item {
        name: "VS Code".into(),
        target: "C:\\vscode.exe".into(),
        category_id: tools_id.clone(),
        ..Default::default()
    };
    assert!(
        state.borrow_mut().manager.add_item(vscode),
        "添加项目应成功"
    );

    // 2) 初始刷新：3 个项目（sample_data）
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "");
    }
    assert_eq!(ui.get_items().row_count(), 2);

    // 3) 搜索新加的项目（跨分类）
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "vs code");
    }
    assert_eq!(ui.get_items().row_count(), 1, "搜索 vs code 应命中 1 项");
    assert_eq!(ui.get_items().row_data(0).unwrap().name.as_str(), "VS Code");

    // 4) Storage roundtrip：save → 新 Storage load → 数据一致
    let cfg = state.borrow().manager.config().clone();
    let path = std::env::temp_dir().join("gorun_e2e_roundtrip.json");
    let storage = Storage::new(path.to_string_lossy().to_string());
    assert!(storage.save(&cfg), "save 应成功");
    let loaded = storage.load().expect("load 应返回配置");
    assert_eq!(loaded.data.items.len(), cfg.data.items.len());
    assert_eq!(loaded.data.categories.len(), cfg.data.categories.len());
    let vs = loaded
        .data
        .items
        .iter()
        .find(|i| i.name == "VS Code")
        .expect("VS Code 应在持久化数据中");
    assert_eq!(vs.target, "C:\\vscode.exe");
    assert_eq!(vs.category_id, tools_id);
    let _ = std::fs::remove_file(&path);
}

/// E2E：删除项目→删除分类（级联）→UI 刷新反映变化。
#[test]
fn test_e2e_delete_item_and_category_cascade() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = MainWindow::new().unwrap();

    // 删除 i1（cat_1 2项 → 1项）
    assert!(
        state.borrow_mut().manager.delete_item("i1"),
        "删除项目应成功"
    );
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "");
    }
    assert_eq!(ui.get_items().row_count(), 1, "删除后 cat_1 剩 1 项");
    assert_eq!(
        ui.get_items().row_data(0).unwrap().name.as_str(),
        "Notepad++"
    );

    // 删除 cat_2（级联删 i3）
    assert!(
        state.borrow_mut().manager.delete_category("cat_2"),
        "删除分类应成功"
    );
    {
        let st = state.borrow();
        crate::ui_sync::refresh_categories_ui(&ui, &st);
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "");
    }
    assert_eq!(ui.get_categories().row_count(), 1, "剩 1 个分类");
    // 搜索已级联删除的项目应无结果
    {
        let st = state.borrow();
        crate::ui_sync::refresh_items_ui(&ui, &st, "cat_1", "minesweeper");
    }
    assert_eq!(ui.get_items().row_count(), 0, "级联删除的项目不应再被搜到");
}

// ===== tray_ui 动作分发补测（headless 可测部分） =====

/// ToggleFollowMouse：翻转 extra_config.follow_mouse 并落盘（经 save_if_modified）。
#[test]
fn test_tray_toggle_follow_mouse_updates_config() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = setup_ui_with_data(vec![], vec![]);

    // 初始无 follow_mouse 配置 → 翻转后应为 "1"
    crate::tray_ui::handle_tray_ui_action(
        crate::tray_ui::TrayUiAction::ToggleFollowMouse,
        &ui,
        &state,
    );
    let st = state.borrow();
    assert_eq!(
        st.manager
            .config()
            .extra_config
            .get("follow_mouse")
            .map(|s| s.as_str()),
        Some("1"),
        "首次翻转 follow_mouse 应置 1"
    );
    drop(st);

    // 再翻转一次 → "0"
    crate::tray_ui::handle_tray_ui_action(
        crate::tray_ui::TrayUiAction::ToggleFollowMouse,
        &ui,
        &state,
    );
    let st = state.borrow();
    assert_eq!(
        st.manager
            .config()
            .extra_config
            .get("follow_mouse")
            .map(|s| s.as_str()),
        Some("0"),
        "二次翻转 follow_mouse 应回 0"
    );
}

/// ToggleLowResident：翻转 low_resident 标志并写入 extra_config。
#[test]
fn test_tray_toggle_low_resident_updates_flag_and_config() {
    let (cats, items) = sample_data();
    let state = setup_app_state(cats, items);
    let ui = setup_ui_with_data(vec![], vec![]);

    let before = state.borrow().low_resident.get();
    crate::tray_ui::handle_tray_ui_action(
        crate::tray_ui::TrayUiAction::ToggleLowResident,
        &ui,
        &state,
    );
    let st = state.borrow();
    assert_eq!(st.low_resident.get(), !before, "low_resident 应翻转");
    assert_eq!(
        st.manager
            .config()
            .extra_config
            .get("low_resident")
            .map(|s| s.as_str()),
        Some("1"),
        "extra_config.low_resident 应写 1（初始 false）"
    );
}

// ===== P2-5 基线行为测试：锁定新建/编辑条目对话框行为（对话框装配重构前建立） =====

/// 构造已 wire_handler 的主窗口与状态（条目菜单/新建对话框回调可用）。
fn setup_wired_ui(
    categories: Vec<Category>,
    items: Vec<Item>,
) -> (MainWindow, Rc<RefCell<AppState>>) {
    let (ui, state, _, _) = setup_wired_ui_full(categories, items);
    (ui, state)
}

/// wire 后的完整句柄组：主窗口 + 状态 + 全局热键管理器 + 热键通知通道。
type WiredUiFull = (
    MainWindow,
    Rc<RefCell<AppState>>,
    Rc<RefCell<GoRun::hotkey::HotkeyManager>>,
    Rc<RefCell<Option<std::sync::mpsc::Sender<()>>>>,
);

/// wire 全量回调并额外返回热键句柄（导入配置等需直接操作热键管理器的测试用）。
fn setup_wired_ui_full(categories: Vec<Category>, items: Vec<Item>) -> WiredUiFull {
    let state = setup_app_state(categories.clone(), items.clone());
    let ui = setup_ui_with_data(categories, items);
    let loc = state.borrow().loc.clone();
    let hotkey_mgr = Rc::new(RefCell::new(GoRun::hotkey::HotkeyManager::new()));
    let (hk_tx, _rx) = mpsc::channel::<()>();
    let hk_shared = Rc::new(RefCell::new(Some(hk_tx)));
    GoRun::handlers::wire_handler(
        &ui,
        state.clone(),
        &loc,
        hotkey_mgr.clone(),
        hk_shared.clone(),
    );
    (ui, state, hotkey_mgr, hk_shared)
}

/// 取当前打开的编辑对话框（wire 后由对话框逻辑存入 state.edit_dialog，
/// Rc 共享句柄；方法调用经自动解引用）。
fn open_dialog(state: &Rc<RefCell<AppState>>) -> Rc<EditDialog> {
    state.borrow().edit_dialog.clone().expect("对话框应已打开")
}

/// 新建路径：save 成功后新增条目（进首个分类）、对话框关闭、状态清空。
#[test]
fn test_edit_dialog_new_save_adds_item() {
    let (cats, items) = sample_data();
    let ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items);
    let before = state.borrow().manager.all_items().len();

    GoRun::handlers::edit_dialog::show_edit_dialog(&ui.as_weak(), &state);
    let dlg = open_dialog(&state);
    dlg.set_item_name("New Entry".into());
    dlg.set_item_target("C:\\newapp.exe".into());
    dlg.invoke_save();

    let st = state.borrow();
    let after = st.manager.all_items();
    assert_eq!(after.len(), before + 1, "保存后应新增一条");
    let added = after.iter().find(|i| i.name == "New Entry").expect("新条目应在列表中");
    assert_eq!(added.target, "C:\\newapp.exe");
    assert!(
        st.manager.categories().iter().any(|c| c.id == added.category_id),
        "新条目应归属有效分类"
    );
    assert!(st.edit_dialog.is_none(), "保存后对话框状态应清空");
}

/// 新建路径：目标为空时校验拦截（错误提示、不新增、对话框保持打开）。
#[test]
fn test_edit_dialog_new_save_validation_blocks() {
    let (cats, items) = sample_data();
    let _ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items.clone());
    let before = state.borrow().manager.all_items().len();

    GoRun::handlers::edit_dialog::show_edit_dialog(
        &_ui.as_weak(),
        &state,
    );
    let dlg = open_dialog(&state);
    dlg.set_item_name("".into());
    dlg.invoke_save();
    assert!(!dlg.get_error_message().to_string().is_empty(), "空名称应有错误提示");
    let st = state.borrow();
    assert_eq!(st.manager.all_items().len(), before, "校验失败不应新增条目");
    assert!(st.edit_dialog.is_some(), "校验失败对话框应保持打开");
}

/// 新建路径：同分类重复 target 拦截（提示且不新增）。
#[test]
fn test_edit_dialog_new_duplicate_target_blocked() {
    let (cats, items) = sample_data();
    let _ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items.clone());
    let existing_target = items[0].target.clone();
    let before = state.borrow().manager.all_items().len();

    GoRun::handlers::edit_dialog::show_edit_dialog(
        &_ui.as_weak(),
        &state,
    );
    let dlg = open_dialog(&state);
    dlg.set_item_name("Dup".into());
    dlg.set_item_target(existing_target.clone().into());
    dlg.invoke_save();
    assert!(
        !dlg.get_error_message().to_string().is_empty(),
        "同分类重复 target 应提示"
    );
    let st = state.borrow();
    assert_eq!(st.manager.all_items().len(), before, "重复 target 不应新增条目");
}

/// 编辑路径：右键菜单 Edit（首项）打开对话框，条目字段预填，save 后更新。
#[test]
fn test_edit_dialog_edit_save_updates_item() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items.clone());
    ui.invoke_item_right_clicked(items[0].id.clone().into(), 0.0, 0.0);
    ui.invoke_menu_item_selected(0); // 条目菜单首项 = Edit
    let dlg = open_dialog(&state);
    let orig = &items[0];
    assert_eq!(dlg.get_item_name().to_string(), orig.name, "应预填条目前名称");
    assert_eq!(
        dlg.get_item_target().to_string(),
        orig.target,
        "应预填条目前目标"
    );
    dlg.set_item_name("Renamed".into());
    dlg.set_item_target("C:\\renamed.exe".into());
    dlg.invoke_save();

    let st = state.borrow();
    let all = st.manager.all_items();
    let updated = all
        .iter()
        .find(|i| i.id == orig.id)
        .expect("原条目应仍存在（编辑非新增）");
    assert_eq!(updated.name, "Renamed");
    assert_eq!(updated.target, "C:\\renamed.exe");
    assert!(st.edit_dialog.is_none());
}

/// 编辑路径：改到同分类其他条目已有 target 时拦截（条目不变、对话框保持打开）。
#[test]
fn test_edit_dialog_edit_duplicate_target_blocked() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items.clone());
    // sample_data 两个条目（i1/i2）同在 cat_1 且 target 不同
    let target_of_second = items[1].target.clone();
    ui.invoke_item_right_clicked(items[0].id.clone().into(), 0.0, 0.0);
    ui.invoke_menu_item_selected(0);
    let dlg = open_dialog(&state);
    dlg.set_item_target(target_of_second.clone().into());
    dlg.invoke_save();
    assert!(
        !dlg.get_error_message().to_string().is_empty(),
        "重复 target 应提示"
    );
    let st = state.borrow();
    let all = st.manager.all_items();
    let first = all
        .iter()
        .find(|i| i.id == items[0].id)
        .unwrap();
    assert_eq!(first.target, items[0].target, "拦截后原 target 不应被改动");
}

/// 取消/关闭路径：cancel 清空对话框状态且不改动条目。
#[test]
fn test_edit_dialog_cancel_clears_state() {
    let (cats, items) = sample_data();
    let _ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items.clone());
    let before = state.borrow().manager.all_items();

    GoRun::handlers::edit_dialog::show_edit_dialog(
        &_ui.as_weak(),
        &state,
    );
    let dlg = open_dialog(&state);
    dlg.invoke_cancel();
    let st = state.borrow();
    assert!(st.edit_dialog.is_none(), "取消后对话框状态应清空");
    assert_eq!(st.manager.all_items(), before, "取消不应改动条目");
}

// ===== H-1/H-2 回归：分类切换必须保证"显示集合 ≡ 运行取项集合" =====

/// keep_search=false（导入配置/新建分类语义）：切换分类必须清空搜索态
/// （state.search_query 与搜索框文本同步清空），界面显示新分类全量条目。
/// 否则显示集合（新分类全量）与运行取项集合（旧搜索结果）索引错位，
/// 可能"点 A 却启动 B"。
#[test]
fn test_switch_category_reset_search_consistency() {
    let (cats, items) = sample_data();
    let ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items);
    // 进入搜索态（"Notepad" 命中 cat_1 的 i1/i2）
    state.borrow_mut().search_query = "Notepad".into();
    ui.set_search_text("Notepad".into());
    // 模拟导入配置/新建分类后的切换：keep_search=false
    GoRun::ui_sync::switch_category(&ui, &state, "cat_2", false);
    {
        let st = state.borrow();
        assert!(st.search_query.is_empty(), "切换后必须清空搜索态（H-1/H-2）");
        assert_eq!(st.current_category_id, "cat_2");
    }
    assert_eq!(ui.get_search_text(), "", "搜索框文本须与搜索态同步清空");
    // 一致性：界面显示集合 == run_item_at_index 将取的集合（cat_2 全量）
    let shown = ui.get_items().row_count();
    let runnable = state.borrow().manager.items("cat_2").len();
    assert_eq!(shown, runnable, "显示集合必须与运行取项集合一致");
    assert_eq!(ui.get_sidebar_selected_index(), 1, "侧栏选中态应同步到 cat_2");
}

/// keep_search=true（侧栏点击/滚轮切页语义）：保留搜索态，列表显示搜索结果，
/// 与 run_item_at_index 的搜索取项集合一致。
#[test]
fn test_switch_category_keep_search_consistency() {
    let (cats, items) = sample_data();
    let ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items);
    state.borrow_mut().search_query = "Notepad".into();
    ui.set_search_text("Notepad".into());
    GoRun::ui_sync::switch_category(&ui, &state, "cat_2", true);
    {
        let st = state.borrow();
        assert_eq!(st.search_query, "Notepad", "keep_search=true 不得清空搜索态");
        assert_eq!(st.current_category_id, "cat_2");
    }
    assert_eq!(ui.get_search_text(), "Notepad");
    let shown = ui.get_items().row_count();
    let runnable = state.borrow().manager.search_items("Notepad").len();
    assert_eq!(shown, runnable, "搜索态下显示集合必须与运行取项集合一致");
}

/// clear_search_and_refresh（Esc 语义）：清空搜索态并显示当前分类全量条目。
#[test]
fn test_clear_search_and_refresh() {
    let (cats, items) = sample_data();
    let ui = setup_ui_with_data(cats.clone(), items.clone());
    let state = setup_app_state(cats, items);
    state.borrow_mut().search_query = "Notepad".into();
    ui.set_search_text("Notepad".into());
    GoRun::ui_sync::clear_search_and_refresh(&ui, &state);
    assert!(state.borrow().search_query.is_empty(), "Esc 后搜索态应清空");
    assert_eq!(ui.get_search_text(), "", "Esc 后搜索框应同步清空");
    let shown = ui.get_items().row_count();
    let cat_id = state.borrow().current_category_id.clone();
    let runnable = state.borrow().manager.items(&cat_id).len();
    assert_eq!(shown, runnable, "清搜索后应显示当前分类全量条目");
}

// ===== 确认框分支回归（P0：防误操作核心路径） =====

/// 在当前弹出的菜单 danger 数组中定位首个危险项索引。
/// 菜单项随状态增删、文案随语言资源变化，禁止硬编码索引：
/// 项目菜单仅 Delete 为 danger；汉堡菜单 danger 含 DelCategory（前）与
/// Exit（末位），首个 danger 即"删除当前分类"。
fn find_first_danger_index(ui: &MainWindow) -> i32 {
    let danger = ui.get_menu_popup_danger();
    for i in 0..danger.row_count() {
        if danger.row_data(i).unwrap() {
            return i as i32;
        }
    }
    panic!("菜单中未找到 danger 项");
}

/// 项目右键菜单（context-menu 系列）的 danger 定位：仅 Delete 为 danger。
fn find_context_danger_index(ui: &MainWindow) -> i32 {
    let danger = ui.get_context_menu_danger();
    for i in 0..danger.row_count() {
        if danger.row_data(i).unwrap() {
            return i as i32;
        }
    }
    panic!("项目菜单中未找到 danger 项");
}

/// 删除条目：右键菜单 Delete → 确认框 ok → 条目删除。
#[test]
fn test_confirm_delete_item_removes_item() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    let before = state.borrow().manager.all_items().len();

    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    let idx = find_context_danger_index(&ui);
    ui.invoke_menu_item_selected(idx);
    assert!(ui.get_confirm_dialog_visible(), "删除确认框应弹出");
    ui.invoke_confirm_dialog_ok();

    assert_eq!(
        state.borrow().manager.all_items().len(),
        before - 1,
        "确认后条目应被删除"
    );
}

/// 删除条目确认框：取消（cancel）不得改动数据。
#[test]
fn test_confirm_cancel_keeps_data() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    let before = state.borrow().manager.all_items().len();

    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    let idx = find_context_danger_index(&ui);
    ui.invoke_menu_item_selected(idx);
    ui.invoke_confirm_dialog_cancel();

    assert_eq!(
        state.borrow().manager.all_items().len(),
        before,
        "取消后条目不得被删除"
    );
}

/// take-once 语义：ok 只消费一次 pending，重复 ok 无二次效果。
#[test]
fn test_confirm_ok_twice_has_single_effect() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    let before = state.borrow().manager.all_items().len();

    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    let idx = find_context_danger_index(&ui);
    ui.invoke_menu_item_selected(idx);
    ui.invoke_confirm_dialog_ok();
    let after_first = state.borrow().manager.all_items().len();
    assert_eq!(after_first, before - 1, "首次 ok 应删除一条");

    ui.invoke_confirm_dialog_ok();
    assert_eq!(
        state.borrow().manager.all_items().len(),
        after_first,
        "pending 已 take，重复 ok 不得二次删除"
    );
}

// ===== "移动到..."折叠子菜单（下钻式）回归 =====

/// 在当前弹出的项目菜单（context-menu-items）中按文本定位索引。
fn find_context_item_index(ui: &MainWindow, text: &str) -> i32 {
    let items = ui.get_context_menu_items();
    for i in 0..items.row_count() {
        if items.row_data(i).unwrap().as_str() == text {
            return i as i32;
        }
    }
    panic!("项目菜单中未找到项: {}", text);
}

/// 下钻流程：右键 → 点"移动到..." → 菜单不关闭且换为 [返回, 目标分类]
/// → 点返回恢复一级 → 再下钻点目标分类 → 条目归属变更。
#[test]
fn test_move_to_submenu_drilldown_and_back() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items.clone());
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;

    // 右键 cat_1 的第一个条目（Notepad，属 cat_1）。
    // invoke 直达 Rust 回调；真实 UI 的 visible=true 由 .slint 侧 ItemGrid
    // handler 设置（invoke 不经过该链路），此处先模拟打开动作。
    ui.set_context_menu_visible(true);
    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    // 一级菜单末位为折叠入口，不再随分类数平铺
    let entry_idx = find_context_item_index(&ui, "移动到...");
    assert!(ui.get_context_menu_visible(), "右键后菜单应可见");

    // 下钻：菜单保持打开，内容换为 [返回, Games]（排除条目当前分类 cat_1）
    ui.invoke_menu_item_selected(entry_idx);
    assert!(ui.get_context_menu_visible(), "下钻后菜单应保持可见");
    assert_eq!(
        find_context_item_index(&ui, "返回"),
        0,
        "二级菜单首项应为返回"
    );
    let games_idx = find_context_item_index(&ui, "Games");
    assert!(games_idx > 0, "二级菜单应含目标分类 Games");

    // 返回：恢复一级菜单（折叠入口仍在，二级菜单内容已不在）
    let back_idx = find_context_item_index(&ui, "返回");
    ui.invoke_menu_item_selected(back_idx);
    assert!(ui.get_context_menu_visible(), "返回后菜单应保持可见");
    let _ = find_context_item_index(&ui, "移动到...");
    let _ = find_context_item_index(&ui, "编辑");
    let items_model = ui.get_context_menu_items();
    for i in 0..items_model.row_count() {
        assert_ne!(
            items_model.row_data(i).unwrap().as_str(),
            "返回",
            "返回一级后不应再有返回项"
        );
    }

    // 再次下钻并选择目标分类：条目移动到 cat_2
    let entry_idx2 = find_context_item_index(&ui, "移动到...");
    ui.invoke_menu_item_selected(entry_idx2);
    let games_idx2 = find_context_item_index(&ui, "Games");
    ui.invoke_menu_item_selected(games_idx2);
    assert!(
        !ui.get_context_menu_visible(),
        "选择目标分类后菜单应关闭"
    );
    let moved = state
        .borrow()
        .manager
        .all_items()
        .into_iter()
        .find(|it| it.id == items[0].id)
        .expect("条目应仍存在");
    assert_eq!(moved.category_id, "cat_2", "条目应移入 Games 分类");
}

/// 单分类时一级菜单不显示"移动到..."（无可移动目标）。
#[test]
fn test_move_to_submenu_hidden_with_single_category() {
    let (mut cats, items) = sample_data();
    cats.truncate(1);
    let items: Vec<Item> = items
        .into_iter()
        .filter(|it| it.category_id == cats[0].id)
        .collect();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;

    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    let items_model = ui.get_context_menu_items();
    for i in 0..items_model.row_count() {
        assert_ne!(
            items_model.row_data(i).unwrap().as_str(),
            "移动到...",
            "单分类不应出现移动到入口"
        );
    }
}

/// 至少保留一个分类：删除最后分类被拒，Toast 提示且数据不变。
#[test]
fn test_confirm_delete_last_category_rejected() {
    let (mut cats, items) = sample_data();
    cats.truncate(1);
    let items: Vec<Item> = items
        .into_iter()
        .filter(|it| it.category_id == cats[0].id)
        .collect();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    let cats_before = state.borrow().manager.categories().len();

    ui.invoke_hamburger_clicked();
    let idx = find_first_danger_index(&ui);
    ui.invoke_menu_popup_selected(idx);
    assert!(ui.get_confirm_dialog_visible(), "删除分类确认框应弹出");
    ui.invoke_confirm_dialog_ok();

    assert_eq!(
        state.borrow().manager.categories().len(),
        cats_before,
        "最后分类不可删除"
    );
    assert!(ui.get_toast_visible(), "拒绝时应弹出 Toast 提示");
    assert_eq!(ui.get_toast_message().as_str(), "至少需要保留一个分类");
}

// ===== 业务路径补测（P1：导入/拖入/滚轮/重命名） =====

/// 按文本在汉堡菜单中定位条目索引（非 danger 项无法用 danger 数组定位）。
fn find_menu_text_index(ui: &MainWindow, text: &str) -> i32 {
    let items = ui.get_menu_popup_items();
    for i in 0..items.row_count() {
        if items.row_data(i).unwrap().as_str() == text {
            return i as i32;
        }
    }
    panic!("汉堡菜单中未找到条目: {}", text);
}

/// import_config_apply：整体替换数据 + 孤儿归首分类 + 会话偏好保留 +
/// 搜索态清空 + 当前分类归一（H-1）。
#[test]
fn test_import_config_apply_replaces_and_preserves_prefs() {
    let (cats, items) = sample_data();
    let (ui, state, hk_mgr, hk_tx) = setup_wired_ui_full(cats, items);
    {
        let mut st = state.borrow_mut();
        st.current_category_id = "cat_2".into();
        st.search_query = "Notepad".into();
        st.manager
            .config_mut()
            .extra_config
            .insert("follow_mouse".into(), "1".into());
    }

    // 导入配置：1 个新分类 + 1 个指向不存在分类的孤儿条目 + 不同的全局热键
    let imported = AppConfig {
        version: "9.9.9".into(),
        data: AppData {
            categories: vec![Category {
                id: "c_new".into(),
                name: "Imported".into(),
                ..Default::default()
            }],
            items: vec![Item {
                id: "it_new".into(),
                name: "New".into(),
                target: "C:\\x.exe".into(),
                category_id: "c_missing".into(),
                ..Default::default()
            }],
        },
        config: Config {
            global_hotkey: "Ctrl+Shift+G".into(),
            ..Default::default()
        },
        extra_config: Default::default(),
    };
    GoRun::handlers::config_io::import_config_apply(
        &ui, &state, &hk_mgr, &hk_tx, "test.json", imported,
    );

    let st = state.borrow();
    assert_eq!(st.manager.all_items().len(), 1, "数据应整体替换");
    assert_eq!(st.manager.categories().len(), 1);
    assert_eq!(st.manager.categories()[0].id, "c_new");
    assert_eq!(
        st.manager.all_items()[0].category_id, "c_new",
        "孤儿条目应归入首分类"
    );
    assert_eq!(
        st.manager.config().extra_config.get("follow_mouse").map(String::as_str),
        Some("1"),
        "会话偏好（跟随鼠标）应保留"
    );
    assert!(st.search_query.is_empty(), "导入后搜索态应清空（H-1）");
    assert_eq!(st.current_category_id, "c_new", "当前分类应归一为首分类");
}

/// 拖入添加幂等：重复 target 第二次拖入不重复添加。
#[test]
fn test_file_dropped_duplicate_target_idempotent() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    let before = state.borrow().manager.all_items().len();

    ui.invoke_file_dropped("NewApp".into(), "C:\\newapp.exe".into());
    let after_first = state.borrow().manager.all_items().len();
    assert_eq!(after_first, before + 1, "首次拖入应新增条目");

    ui.invoke_file_dropped("NewApp".into(), "C:\\newapp.exe".into());
    assert_eq!(
        state.borrow().manager.all_items().len(),
        after_first,
        "重复 target 应幂等跳过"
    );
}

/// 滚轮切页首尾回绕：首分类向上滚到末分类，末分类向下滚回首分类。
#[test]
fn test_wheel_switch_wraps_around() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    state.borrow_mut().current_category_id = "cat_1".into();

    ui.invoke_wheel_switch(-1);
    assert_eq!(
        state.borrow().current_category_id, "cat_2",
        "首分类向上滚应回绕到末分类"
    );
    ui.invoke_wheel_switch(1);
    assert_eq!(
        state.borrow().current_category_id, "cat_1",
        "末分类向下滚应回绕回首分类"
    );
}

/// 分类重命名：空名（含纯空白）拒绝并保持对话框打开；正常名生效落盘。
#[test]
fn test_rename_category_empty_name_rejected() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    state.borrow_mut().current_category_id = "cat_1".into();

    ui.invoke_hamburger_clicked();
    let idx = find_menu_text_index(&ui, "重命名当前分类");
    ui.invoke_menu_popup_selected(idx);
    assert!(ui.get_input_dialog_visible(), "重命名对话框应打开");

    ui.set_input_dialog_text("   ".into());
    ui.invoke_input_dialog_ok();
    assert_eq!(
        state.borrow().manager.categories()[0].name,
        "Programs",
        "空名应被拒绝，名称不变"
    );
    assert!(ui.get_input_dialog_visible(), "空名拒绝后对话框应保持打开");

    ui.set_input_dialog_text("Renamed".into());
    ui.invoke_input_dialog_ok();
    assert_eq!(
        state.borrow().manager.categories()[0].name, "Renamed",
        "正常名应生效"
    );
}

/// 设置页：日志档位切换写 extra_config（0=warn 1=info 2=debug）。
#[test]
fn test_settings_log_changed_persists() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    ui.invoke_settings_log_changed(2);
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("log_level")
            .map(String::as_str),
        Some("debug"),
        "档位 2 应写入 debug"
    );

    ui.invoke_settings_log_changed(0);
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("log_level")
            .map(String::as_str),
        Some("warn"),
        "档位 0 应写入 warn"
    );
}

/// 设置页：自动隐藏开关同步写 extra_config 与运行时共享标志。
#[test]
fn test_settings_auto_hide_toggled_updates_flag() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    ui.invoke_settings_auto_hide_toggled(true);
    {
        let st = state.borrow();
        assert!(
            st.auto_hide_flag.load(std::sync::atomic::Ordering::Relaxed),
            "开启后共享标志应为 true"
        );
        assert_eq!(
            st.manager.config().extra_config.get("auto_hide").map(String::as_str),
            Some("1"),
            "开启后 extra_config 应记录 1"
        );
    }

    ui.invoke_settings_auto_hide_toggled(false);
    let st = state.borrow();
    assert!(!st.auto_hide_flag.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(
        st.manager.config().extra_config.get("auto_hide").map(String::as_str),
        Some("0")
    );
}

/// 设置页：全屏勿扰开关同步写 extra_config 与运行时共享标志（模块静态镜像）。
#[test]
fn test_settings_dnd_toggled_updates_flag() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    ui.invoke_settings_dnd_toggled(true);
    {
        let st = state.borrow();
        assert!(GoRun::fullscreen_dnd::is_enabled(), "开启后共享标志应为 true");
        assert_eq!(
            st.manager
                .config()
                .extra_config
                .get("fullscreen_dnd")
                .map(String::as_str),
            Some("1"),
            "开启后 extra_config 应记录 1"
        );
    }

    ui.invoke_settings_dnd_toggled(false);
    let st = state.borrow();
    assert!(!GoRun::fullscreen_dnd::is_enabled());
    assert_eq!(
        st.manager
            .config()
            .extra_config
            .get("fullscreen_dnd")
            .map(String::as_str),
        Some("0")
    );
}

// ===== 设置页全局快捷键行（settings_hotkey_apply） =====

/// 设置页全局快捷键：非法串拒绝——配置保持旧键，行内展示格式错误消息。
#[test]
fn test_settings_hotkey_apply_invalid_keeps_old() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    let old_hk = state.borrow().manager.config().config.global_hotkey.clone();
    ui.set_settings_hotkey_text("NotAHotkey".into());
    ui.invoke_settings_hotkey_apply();
    assert_eq!(
        state.borrow().manager.config().config.global_hotkey,
        old_hk,
        "非法键应保持当前配置不变"
    );
    assert!(
        ui.get_settings_hotkey_msg_error(),
        "非法键应展示错误消息"
    );
    assert!(
        ui.get_settings_hotkey_msg().as_str().contains("格式无效"),
        "应提示格式无效: {}",
        ui.get_settings_hotkey_msg().as_str()
    );
}

/// 设置页全局快捷键：与当前值相同 → 静默无操作并清除残留消息。
#[test]
fn test_settings_hotkey_apply_same_value_noop() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    let cur = state.borrow().manager.config().config.global_hotkey.clone();
    ui.set_settings_hotkey_msg("stale-msg".into());
    ui.set_settings_hotkey_text(cur.clone().into());
    ui.invoke_settings_hotkey_apply();
    assert_eq!(
        state.borrow().manager.config().config.global_hotkey,
        cur,
        "同值应用不应改动配置"
    );
    assert!(
        ui.get_settings_hotkey_msg().as_str().is_empty(),
        "同值应用应清除消息"
    );
}

/// （Windows）设置页全局快捷键：合法键注册成功 → 配置更新、行内成功消息。
/// 非 Windows 平台 register 约定返回 false（热键泵不支持），成功路径仅 Windows 验证。
#[cfg(windows)]
#[test]
fn test_settings_hotkey_apply_valid_registers() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    ui.set_settings_hotkey_text("Ctrl+Shift+D".into());
    ui.invoke_settings_hotkey_apply();
    assert_eq!(
        state.borrow().manager.config().config.global_hotkey,
        "Ctrl+Shift+D",
        "合法键应更新配置"
    );
    assert!(
        !ui.get_settings_hotkey_msg_error(),
        "注册成功应展示成功消息"
    );
    assert!(
        ui.get_settings_hotkey_msg().as_str().contains("Ctrl+Shift+D"),
        "成功消息应包含新键: {}",
        ui.get_settings_hotkey_msg().as_str()
    );
}

// ===== 运行全部：双重确认（P0 防误批量启动） =====

/// 运行全部双重确认：第一道确认 → ok → 第二道确认（含数量）；
/// 取消第二道 → 关闭且任何条目 run_count 不变（未执行）。
#[test]
fn test_run_all_double_confirm_and_cancel() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;

    // 背景右键弹出菜单，按文本定位"运行全部"（禁止硬编码索引）
    ui.invoke_background_right_clicked(10.0, 10.0);
    let idx = find_context_item_index(&ui, "运行全部");
    ui.invoke_menu_item_selected(idx);

    // 第一道确认：运行分类提示
    assert!(ui.get_confirm_dialog_visible(), "第一道确认应弹出");
    assert!(
        ui.get_confirm_dialog_message().as_str().contains("运行分类"),
        "第一道确认应提示运行分类"
    );
    ui.invoke_confirm_dialog_ok();

    // 第二道确认：含将运行的项目数量
    assert!(ui.get_confirm_dialog_visible(), "第二道确认应弹出");
    let msg2 = ui.get_confirm_dialog_message().as_str().to_string();
    assert!(
        msg2.contains("连续运行") && msg2.contains("2 个项目"),
        "第二道确认应含数量与连续运行提示，实际：{msg2}"
    );

    // 取消第二道（真实流程：组件先关弹窗再回调取消）→ 未执行任何条目
    ui.set_confirm_dialog_visible(false);
    ui.invoke_confirm_dialog_cancel();
    assert!(!ui.get_confirm_dialog_visible(), "取消后确认框应关闭");
    let ran: i32 = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .map(|i| i.run_count)
        .sum();
    assert_eq!(ran, 0, "取消后不得执行任何条目");
}

// ===== P0 缺口补测：主题持久化 / 图标缓存文件级联删除 / 运行结果队列 / 条目热键 =====

/// 主题切换：UI 状态翻转且 extra_config "theme" 键落盘（"0"=Light/"1"=Dark）。
#[test]
fn test_theme_toggle_persists_extra_config() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    assert!(!ui.get_is_dark_theme(), "默认应为浅色主题");
    ui.invoke_toggle_theme();
    assert!(ui.get_is_dark_theme(), "切换后应为深色主题");
    assert_eq!(
        state.borrow().manager.config().extra_config.get("theme"),
        Some(&"1".to_string()),
        "深色主题应持久化 theme=1"
    );
    ui.invoke_toggle_theme();
    assert!(!ui.get_is_dark_theme(), "再次切换应回到浅色");
    assert_eq!(
        state.borrow().manager.config().extra_config.get("theme"),
        Some(&"0".to_string()),
        "切回浅色应持久化 theme=0"
    );
}

/// 删除条目：磁盘上的图标缓存文件应随条目同步删除（缓存键按条目字段重算）。
#[test]
fn test_delete_item_removes_cached_icon_file() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id;

    // 预置条目 i1 对应的图标缓存文件（cache_path 由条目字段重算，与删除路径同构）
    let item = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .cloned()
        .unwrap();
    let cache_file = state.borrow().icon_cache.cache_path(&item);
    std::fs::write(&cache_file, b"fake-icon").unwrap();
    assert!(cache_file.exists(), "预置缓存文件应存在");

    // M14：右键回调按 item_id，取当前分类首条目 id
    let first_id = {
        let st = state.borrow();
        st.manager.items(&st.current_category_id)[0].id.clone()
    };
    ui.invoke_item_right_clicked(first_id.into(), 10.0, 10.0);
    let idx = find_context_danger_index(&ui);
    ui.invoke_menu_item_selected(idx);
    assert!(ui.get_confirm_dialog_visible(), "删除确认框应弹出");
    ui.invoke_confirm_dialog_ok();

    assert_eq!(state.borrow().manager.all_items().len(), 2, "条目应被删除");
    assert!(
        !cache_file.exists(),
        "删除条目应同步删除其磁盘图标缓存文件"
    );
}

/// 删除分类级联：分类内条目的图标缓存文件随级联删除；保留分类的缓存不动。
#[test]
fn test_delete_category_removes_cached_icon_files() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    // 当前分类切到 cat_2（含 i3）：汉堡菜单 danger 项删除的是当前分类
    state.borrow_mut().current_category_id = "cat_2".into();

    let (i2, i3) = {
        let all = state.borrow().manager.all_items();
        let a = all.iter().find(|i| i.id == "i2").cloned().unwrap();
        let b = all.iter().find(|i| i.id == "i3").cloned().unwrap();
        (a, b)
    };
    let p2 = state.borrow().icon_cache.cache_path(&i2);
    let p3 = state.borrow().icon_cache.cache_path(&i3);
    std::fs::write(&p2, b"fake-icon").unwrap();
    std::fs::write(&p3, b"fake-icon").unwrap();

    ui.invoke_hamburger_clicked();
    let idx = find_first_danger_index(&ui);
    ui.invoke_menu_popup_selected(idx);
    assert!(ui.get_confirm_dialog_visible(), "删除分类确认框应弹出");
    ui.invoke_confirm_dialog_ok();

    let cats_guard = state.borrow();
    let cats_after = cats_guard.manager.categories();
    assert_eq!(cats_after.len(), 1, "应删掉当前分类，保留最后一个");
    assert!(cats_after.iter().any(|c| c.id == "cat_1"));
    assert!(!p3.exists(), "被删分类内条目的缓存文件应级联删除");
    assert!(p2.exists(), "保留分类的条目缓存文件不应被动");
}

/// 运行结果队列：失败结果由工作线程推入、drain 清空且不增运行计数；
/// 成功结果 drain 时回写运行计数（M-5/M-6 队列语义）。
/// 两平台均安全：execute 对不存在目标在 ShellExecute 之前即返回 FileNotFound。
#[test]
fn test_run_failure_queued_drain_success_increments_count() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id;

    // 点击首条（目标在两平台 CI 环境均不存在）→ 异步线程推入失败结果
    ui.invoke_item_tile_clicked(0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let n = state
            .borrow()
            .pending_run_results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        if n > 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "运行结果应在 3 秒内推入队列"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let drained = GoRun::ui_sync::drain_run_results(&state);
    assert_eq!(drained.len(), 1, "drain 应取走运行结果");
    assert!(!drained[0].success, "不存在目标的运行应失败");
    assert!(
        state.borrow().pending_run_results.lock().unwrap().is_empty(),
        "drain 后队列应清空"
    );
    let count = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .unwrap()
        .run_count;
    assert_eq!(count, 0, "失败运行不应递增运行计数");
    assert!(
        !state.borrow().run_count_dirty,
        "失败结果不应置位排序刷新标志"
    );

    // 成功结果：drain 时回写运行计数
    {
        let st = state.borrow_mut();
        let mut q = st.pending_run_results.lock().unwrap();
        q.push(GoRun::app_state::RunOutcome {
            item_id: "i1".into(),
            item_name: "Notepad".into(),
            success: true,
            error: GoRun::model::RunError::None,
        });
    }
    let drained2 = GoRun::ui_sync::drain_run_results(&state);
    assert_eq!(drained2.len(), 1, "成功结果应被取走");
    let count2 = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .unwrap()
        .run_count;
    assert_eq!(count2, 1, "成功结果 drain 后运行计数应 +1");
    assert!(
        state.borrow().run_count_dirty,
        "成功结果应置位排序刷新标志（主 Timer 消费）"
    );
}

/// 背景菜单"常用优先"开关：按打开次数动态排序，切换即时刷新列表并持久化偏好。
#[test]
fn test_usage_sort_toggle_via_background_menu() {
    let (cats, mut items) = sample_data();
    items[1].run_count = 5;
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id.clone();

    // 初始关闭态：数组序（Notepad 在前）
    ui.invoke_background_right_clicked(10.0, 10.0);
    let on_idx = find_context_item_index(&ui, "启用常用优先");
    ui.invoke_menu_item_selected(on_idx);
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("sort_by_usage")
            .map(String::as_str),
        Some("1"),
        "开关应写入 extra_config（save_if_modified 负责落盘）"
    );
    assert_eq!(
        ui.get_items().row_data(0).unwrap().name.as_str(),
        "Notepad++",
        "开启后最常用项应排到首位"
    );

    // 再次切换关闭：恢复数组序
    ui.invoke_background_right_clicked(10.0, 10.0);
    let off_idx = find_context_item_index(&ui, "关闭常用优先");
    ui.invoke_menu_item_selected(off_idx);
    assert_eq!(
        ui.get_items().row_data(0).unwrap().name.as_str(),
        "Notepad",
        "关闭后应恢复手动数组序"
    );
}

/// 条目热键：有效热键保存后同步注册无失败；清空后空集合同步正常。
/// （非 Windows 平台不支持条目热键，sync 约定不报失败，见 hotkey 泵实现）
#[test]
fn test_item_hotkey_sync_valid_then_cleared() {
    let (cats, items) = sample_data();
    let (_ui, state) = setup_wired_ui(cats, items);

    let mut it = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .cloned()
        .unwrap();
    it.hotkey = "Ctrl+Shift+F8".into();
    state.borrow_mut().manager.update_item(&it);

    let failed = GoRun::ui_sync::sync_item_hotkeys(&state.borrow());
    assert!(failed.is_empty(), "有效热键同步注册不应失败: {failed:?}");

    it.hotkey = String::new();
    state.borrow_mut().manager.update_item(&it);
    let failed2 = GoRun::ui_sync::sync_item_hotkeys(&state.borrow());
    assert!(failed2.is_empty(), "热键清空（空集合）同步不应失败: {failed2:?}");
}

/// （Windows）两条目共用同一热键：后注册者必须失败上报，不得静默吞掉。
#[cfg(windows)]
#[test]
fn test_item_hotkey_conflict_reported_on_windows() {
    let (cats, items) = sample_data();
    let (_ui, state) = setup_wired_ui(cats, items);

    let mut it1 = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .cloned()
        .unwrap();
    it1.hotkey = "Ctrl+Shift+F8".into();
    let mut it2 = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i2")
        .cloned()
        .unwrap();
    it2.hotkey = "Ctrl+Shift+F8".into();
    state.borrow_mut().manager.update_item(&it1);
    state.borrow_mut().manager.update_item(&it2);

    let failed = GoRun::ui_sync::sync_item_hotkeys(&state.borrow());
    assert!(
        failed.iter().any(|f| f == "Ctrl+Shift+F8"),
        "冲突热键应上报失败: {failed:?}"
    );
}

/// （Windows）不可解析的热键串（含 `+` 键位无法表达的组合）应失败上报。
#[cfg(windows)]
#[test]
fn test_item_hotkey_invalid_string_reported_on_windows() {
    let (cats, items) = sample_data();
    let (_ui, state) = setup_wired_ui(cats, items);

    let mut it = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .find(|i| i.id == "i1")
        .cloned()
        .unwrap();
    it.hotkey = "Ctrl++".into();
    state.borrow_mut().manager.update_item(&it);

    let failed = GoRun::ui_sync::sync_item_hotkeys(&state.borrow());
    assert!(
        failed.iter().any(|f| f == "Ctrl++"),
        "非法热键串应上报失败: {failed:?}"
    );
}

// ===== P1 缺口补测：背景图恢复 / 视图跟随 / 拖放消费 / 剪贴板 / 开机自启 =====

/// 背景图恢复链（ui_sync::restore_background_image）：
/// 无键不动 → 有效图片铺底生效 → 暗化遮罩随同恢复 → 失效路径降级并清除键。
#[test]
fn test_background_image_restore_valid_and_invalid() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    // 无背景键：恢复调用无副作用
    GoRun::ui_sync::restore_background_image(&ui, &state);
    assert!(!ui.get_has_bg_image(), "无背景键时不应铺底");

    // 有效图片：复用仓库应用图标（解码管线支持 ico）
    let bg_path = std::env::temp_dir().join(format!("gorun_bg_test_{}.ico", std::process::id()));
    std::fs::write(&bg_path, include_bytes!("../../resources/icons/app.ico")).unwrap();
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("background_image".into(), bg_path.to_string_lossy().to_string());
    GoRun::ui_sync::restore_background_image(&ui, &state);
    assert!(ui.get_has_bg_image(), "有效背景图应铺底生效");

    // 暗化遮罩：40% → bg_dim 0.4
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("background_dim_enabled".into(), "1".into());
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("background_dim".into(), "40".into());
    GoRun::ui_sync::restore_background_image(&ui, &state);
    assert!(ui.get_bg_dim_enabled(), "暗化开关应恢复");
    assert!((ui.get_bg_dim() - 0.4).abs() < 0.001, "暗化浓度应恢复（40% → 0.4）");

    // 失效路径：降级纯色并清除键（键清除后后续启动不再尝试该路径）
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("background_image".into(), "/no/such/background.png".into());
    GoRun::ui_sync::restore_background_image(&ui, &state);
    assert!(
        !state
            .borrow()
            .manager
            .config()
            .extra_config
            .contains_key("background_image"),
            "失效路径应被清除"
    );
    let _ = std::fs::remove_file(&bg_path);
}

/// 按分类视图类型：切换分类后视图跟随该分类的 view_type（各分类独立互不影响）。
#[test]
fn test_view_type_follows_category_independently() {
    let (mut cats, items) = sample_data();
    cats[0].view_type = ViewType::Icon;
    cats[1].view_type = ViewType::List;
    let (ui, state) = setup_wired_ui(cats, items);

    ui.invoke_category_selected(0);
    assert!(ui.get_is_icon_view(), "cat_1 图标模式应生效");

    ui.invoke_category_selected(1);
    assert!(!ui.get_is_icon_view(), "cat_2 列表模式，不应受 cat_1 影响");

    ui.invoke_toggle_view();
    assert!(ui.get_is_icon_view(), "切换后 cat_2 应翻转为图标模式");
    let view2 = state.borrow().manager.categories()[1].view_type.clone();
    assert_eq!(view2, ViewType::Icon, "切换应写回当前分类的 view_type");

    ui.invoke_category_selected(0);
    assert!(ui.get_is_icon_view(), "cat_1 应保持图标模式");
}

/// （Windows）拖放消费线程：Drop 消息 → file-dropped 回调 → 条目入当前分类；
/// 一次落下多文件应批量添加。
#[cfg(windows)]
#[test]
fn test_drop_consumer_drop_message_adds_items_batch() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id.clone();
    let before = state.borrow().manager.items(&cat_id).len();

    let base = std::env::temp_dir().join(format!("gorun_drop_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let f1 = base.join("dropa.txt");
    let f2 = base.join("dropb.txt");
    std::fs::write(&f1, b"a").unwrap();
    std::fs::write(&f2, b"b").unwrap();

    // 消费线程把 Drop 经 invoke_from_event_loop 转发回 UI 线程；testing 后端
    // 无事件循环代理（threading 必须为 false，见 init_testing_backend 注释），
    // 故在测试线程直接调用转发闭包所用的同一生产逻辑，覆盖多文件批量入列。
    GoRun::drop_handler::apply_drop_paths(&ui, &[f1.clone(), f2.clone()]);

    let names: Vec<String> = state
        .borrow()
        .manager
        .items(&cat_id)
        .iter()
        .map(|i| i.name.clone())
        .collect();
    assert!(
        names.iter().any(|n| n == "dropa") && names.iter().any(|n| n == "dropb"),
        "拖入文件应以文件名为条目名入列: {names:?}"
    );
    assert_eq!(
        state.borrow().manager.items(&cat_id).len(),
        before + 2,
        "一次落下多文件应批量添加两条"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// （Windows）MouseLeft 自动隐藏门控：开关关闭时消费线程不进入延迟窗口且保持存活；
/// 开关打开时延迟窗口内回到窗口取消隐藏，窗口内到达的 Drop 不丢（L-12）。
#[cfg(windows)]
#[test]
fn test_drop_consumer_mouse_left_gate() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id.clone();
    let count = || state.borrow().manager.items(&cat_id).len();

    let auto_hide = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<GoRun::platform::DropMessage>();
    GoRun::drop_handler::spawn_drop_consumer(ui.as_weak(), rx, auto_hide.clone());

    let base = std::env::temp_dir().join(format!("gorun_drop_gate_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let f1 = base.join("gate_a.txt");
    let f2 = base.join("gate_b.txt");
    std::fs::write(&f1, b"a").unwrap();
    std::fs::write(&f2, b"b").unwrap();

    // 开关关闭：MouseLeft 被忽略（线程继续存活，不进延迟窗口）
    tx.send(GoRun::platform::DropMessage::MouseLeft).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    tx.send(GoRun::platform::DropMessage::Drop(vec![f1])).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while count() < 1 {
        slint::platform::update_timers_and_animations();
        assert!(
            std::time::Instant::now() < deadline,
            "开关关闭时 Drop 仍应被消费（线程存活）"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // 开关打开：MouseLeft 进入 1s 延迟窗口，MouseEnter 取消隐藏；
    // 窗口内到达的 Drop 不丢（延迟窗口收集后统一转发）
    auto_hide.store(true, std::sync::atomic::Ordering::Relaxed);
    tx.send(GoRun::platform::DropMessage::MouseLeft).unwrap();
    tx.send(GoRun::platform::DropMessage::MouseEnter).unwrap();
    tx.send(GoRun::platform::DropMessage::Drop(vec![f2])).unwrap();
    let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while count() < 2 {
        slint::platform::update_timers_and_animations();
        assert!(std::time::Instant::now() < deadline2, "延迟窗口内的 Drop 不应丢失");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(tx);
    let _ = std::fs::remove_dir_all(&base);
}

/// （Windows）剪贴板文件列表往返：写入 CF_HDROP 文件列表后 clipboard_files
/// 应读回原路径（粘贴入分类依赖本管线）；结束清空剪贴板避免污染后续测试。
#[cfg(windows)]
#[test]
fn test_clipboard_files_roundtrip() {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Ole::CF_HDROP;

    let p1 = std::env::temp_dir().join(format!("gorun_clip_a_{}.txt", std::process::id()));
    let p2 = std::env::temp_dir().join(format!("gorun_clip_b_{}.txt", std::process::id()));
    std::fs::write(&p1, b"a").unwrap();
    std::fs::write(&p2, b"b").unwrap();

    // HDROP 格式：DROPFILES 头（共 20 字节：pFiles=20——文件列表相对结构体
    // 起始的偏移即结构体大小；pt={0,0}；fNC=0；fWide=1 表示 UTF-16，小端写出）
    // + 每条路径 NUL 结尾 + 尾部双 NUL（DragQueryFileW 依赖）
    let w1: Vec<u16> = p1.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let w2: Vec<u16> = p2.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut data: Vec<u16> = vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    data.extend_from_slice(&w1);
    data.extend_from_slice(&w2);
    data.push(0);

    // 句柄在 SetClipboardData 成功后归系统所有（系统负责释放），不得 GlobalFree
    unsafe {
        OpenClipboard(Some(HWND::default())).unwrap();
        EmptyClipboard().unwrap();
        let h = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2).unwrap();
        let ptr = GlobalLock(h) as *mut u16;
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(h);
        SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(h.0))).unwrap();
        CloseClipboard().unwrap();
    }

    let got = GoRun::clipboard::clipboard_files();
    assert_eq!(got.len(), 2, "剪贴板应读回 2 个文件路径");
    assert_eq!(got[0], p1);
    assert_eq!(got[1], p2);

    // 清理：清空剪贴板与临时文件
    unsafe {
        OpenClipboard(Some(HWND::default())).unwrap();
        EmptyClipboard().unwrap();
        CloseClipboard().unwrap();
    }
    let _ = std::fs::remove_file(&p1);
    let _ = std::fs::remove_file(&p2);
}

/// （Windows）开机自启开关：两次切换应得相反状态（注册表为唯一事实源），
/// 收尾确保还原为关闭，不污染 runner。
#[cfg(windows)]
#[test]
fn test_autostart_toggle_registry_roundtrip() {
    let first = GoRun::tray::toggle_autostart().expect("Windows CI 上注册表操作应成功");
    let second = GoRun::tray::toggle_autostart().expect("第二次切换也应成功");
    assert_ne!(first, second, "两次切换应得相反状态");
    if second {
        assert!(
            GoRun::tray::toggle_autostart().unwrap(),
            "收尾切换应成功"
        );
    }
    assert!(
        !GoRun::tray::is_autostart_enabled(),
        "收尾后开机自启应为关闭"
    );
}

// ===== P2/P3 缺口补测：运行全部结果队列 / 托盘动作 / 一键清理 / 设置档位 =====

/// 运行全部：双确认通过后批量执行；两项目均不存在（execute 存在性预检在
/// ShellExecute 之前返回 FileNotFound，两平台一致且无系统弹窗）→ 全部失败，
/// 完成后经 100ms 轮询 Timer 弹"成功 0, 失败 2"汇总 Toast，且不写运行计数。
#[test]
fn test_run_all_reports_failure_summary() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    let cat_id = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = cat_id;

    ui.invoke_background_right_clicked(10.0, 10.0);
    let idx = find_context_item_index(&ui, "运行全部");
    ui.invoke_menu_item_selected(idx);
    ui.invoke_confirm_dialog_ok();
    assert!(ui.get_confirm_dialog_visible(), "第二道确认应弹出");
    // 轮询 Timer 对不可见窗口会取消剩余批次：先显示窗口再执行第二道确认
    ui.show();
    ui.invoke_confirm_dialog_ok();

    // 工作线程批量执行（批间 50ms）→ 100ms 轮询 Timer 发现 done → 弹汇总
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        slint::platform::update_timers_and_animations();
        if ui.get_toast_visible() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "运行全部应在 10 秒内完成并弹汇总提示"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let msg = ui.get_toast_message().as_str().to_string();
    assert!(
        msg.contains("成功 0") && msg.contains("失败 2"),
        "汇总应含成功/失败计数（0/2）: {msg}"
    );
    let total: i32 = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .map(|i| i.run_count)
        .sum();
    assert_eq!(total, 0, "全部失败不得写运行计数");
}

/// 托盘 UI 动作：跟随鼠标 / 低驻留切换应翻转配置开关并标脏落盘。
#[test]
fn test_tray_ui_actions_toggle_and_persist() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    GoRun::tray_ui::handle_tray_ui_action(
        GoRun::tray_ui::TrayUiAction::ToggleFollowMouse,
        &ui,
        &state,
    );
    assert!(
        state
            .borrow()
            .manager
            .config()
            .extra_get_bool("follow_mouse"),
        "跟随鼠标开关应翻转为开并持久化"
    );

    GoRun::tray_ui::handle_tray_ui_action(
        GoRun::tray_ui::TrayUiAction::ToggleLowResident,
        &ui,
        &state,
    );
    let st = state.borrow();
    assert!(st.low_resident.get(), "低驻留标志应翻转为开");
    assert!(
        st.manager.config().extra_get_bool("low_resident"),
        "低驻留开关应持久化"
    );
}

/// 一键清理无效条目：后台扫描识别无效项 → 确认框预览 → 确认后批量删除，
/// 有效条目保留（扫描经轮询 Timer 回送，testing 后端需手动泵事件）。
#[test]
fn test_clean_invalid_scan_removes_invalid_keeps_valid() {
    let (cats, mut items) = sample_data();
    // i1 空目标（必无效）；i2 指向真实存在的文件（有效）；i3 目标两平台 CI 均不存在（无效）
    items.iter_mut().find(|i| i.id == "i1").unwrap().target = String::new();
    let valid_path =
        std::env::temp_dir().join(format!("gorun_valid_target_{}.txt", std::process::id()));
    std::fs::write(&valid_path, b"ok").unwrap();
    items
        .iter_mut()
        .find(|i| i.id == "i2")
        .unwrap()
        .target = valid_path.to_string_lossy().to_string();
    let (ui, state) = setup_wired_ui(cats, items);

    ui.invoke_hamburger_clicked();
    let idx = find_menu_text_index(&ui, "清理无效条目…");
    ui.invoke_menu_popup_selected(idx);

    // 轮询 Timer（50ms）收到扫描结果后弹确认框：手动泵事件直至弹出
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        slint::platform::update_timers_and_animations();
        if ui.get_confirm_dialog_visible() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "扫描结果应在 5 秒内弹出确认框"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let msg = ui.get_confirm_dialog_message().as_str().to_string();
    assert!(
        msg.contains("Notepad") && msg.contains("Minesweeper"),
        "预览应列出无效条目名称: {msg}"
    );
    assert!(!msg.contains("Notepad++"), "有效条目不应出现在预览: {msg}");

    ui.invoke_confirm_dialog_ok();
    let ids: Vec<String> = state
        .borrow()
        .manager
        .all_items()
        .iter()
        .map(|i| i.id.clone())
        .collect();
    assert!(
        ids.contains(&"i2".to_string()) && !ids.contains(&"i1".to_string())
            && !ids.contains(&"i3".to_string()),
        "确认后无效条目应被删除、有效条目保留: {ids:?}"
    );
    let _ = std::fs::remove_file(&valid_path);
}

/// 设置页档位：图标大小写 extra 并同步全局提取尺寸（同档重选为 no-op），
/// 字号档位写 extra；收尾还原默认档避免跨测试污染缓存键。
#[test]
fn test_settings_icon_font_size_persists() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    // 选与当前全局尺寸不同的档位（0=32 或 2=64）保证写入路径可达
    let target_idx: i32 = if GoRun::icon_cache::current_icon_size() == 32 {
        2
    } else {
        0
    };
    ui.invoke_settings_icon_size_changed(target_idx);
    let size: i32 = if target_idx == 0 {
        32
    } else {
        64
    };
    assert_eq!(
        GoRun::icon_cache::current_icon_size(),
        size,
        "全局图标提取尺寸应随档位更新"
    );
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("icon_size"),
        Some(&size.to_string()),
        "图标大小档位应持久化"
    );

    // 字号：index 0=小(0.85)，写 extra "0" 并注入缩放
    ui.invoke_settings_font_size_changed(0);
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("font_size"),
        Some(&"0".to_string()),
        "字号档位应持久化"
    );
    assert!((ui.get_font_scale() - 0.85).abs() < 0.001, "缩放应注入 UI");

    // 还原默认档（48/中），避免污染后续测试的图标缓存键
    ui.invoke_settings_icon_size_changed(1);
    ui.invoke_settings_font_size_changed(1);
    assert_eq!(
        GoRun::icon_cache::current_icon_size(),
        48,
        "收尾应还原默认图标尺寸"
    );
}

/// 字体族切换：选"默认"清空配置并注入空串到主窗口；未知 label 兜底回默认，
/// 不 panic。候选列表依赖后台扫描（非测试可注入），故覆盖默认/兜底两条分支。
#[test]
fn test_settings_font_family_changed_persists() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);

    // 预置已有字体配置，验证切回"默认"时清空并注入空串
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("font_family".into(), "Segoe UI".into());

    // 默认项文案与回调内 tr("SI_Font_Default") 同源（同一 loc），不依赖模型注入
    let default_label = state
        .borrow()
        .loc
        .borrow()
        .tr("SI_Font_Default")
        .to_string();
    assert!(!default_label.is_empty(), "默认项文案不应为空");

    ui.invoke_settings_font_family_changed(default_label.into());
    assert_eq!(
        state
            .borrow()
            .manager
            .config()
            .extra_config
            .get("font_family"),
        Some(&"".to_string()),
        "选默认应清空字体族配置"
    );
    assert_eq!(
        ui.get_font_family().as_str(),
        "",
        "默认应注入空串到主窗口"
    );

    // 未知 label（不在候选列表）：兜底回默认，不 panic、不写入非空值。
    // 先恢复非空配置，避免同值短路跳过写入路径。
    state
        .borrow_mut()
        .manager
        .config_mut()
        .extra_config
        .insert("font_family".into(), "Segoe UI".into());
    ui.invoke_settings_font_family_changed("某不存在的字体".into());
    assert_eq!(
        ui.get_font_family().as_str(),
        "",
        "未知 label 应兜底为空"
    );
}

/// 搜索 300ms 防抖：搜索文本立即写状态，UI 过滤结果须待防抖窗口到期才刷新
/// （Timer 由闭包持有，testing 后端需手动泵事件 + 真实等待）。
#[test]
fn test_search_debounce_applies_after_window() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items);
    state.borrow_mut().current_category_id = "cat_1".into();

    ui.invoke_search_changed("Notepad".into());
    assert_eq!(
        state.borrow().search_query.as_str(),
        "Notepad",
        "搜索文本应立即写入状态"
    );

    // 100ms 处仍在 300ms 窗口内：UI 视图未过滤（仍为初始全量 3 条）
    std::thread::sleep(std::time::Duration::from_millis(100));
    slint::platform::update_timers_and_animations();
    assert_eq!(
        ui.get_items().row_count(),
        3,
        "防抖窗口到期前 UI 应保持未过滤视图"
    );

    // 泵事件直至 300ms Timer 触发（窗口到期后过滤生效）
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        slint::platform::update_timers_and_animations();
        if ui.get_items().row_count() == 2 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "搜索过滤应在 300ms 防抖窗口后生效"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(
        ui.get_items().row_count(),
        2,
        "搜索结果应为 2 条 Notepad 条目（Minesweeper 不命中）"
    );
}

/// M14：右键菜单按 item_id 寻址——右键后搜索态变化使行索引错位时，
/// 不得误操作列表当前首项（旧实现点 A 却编辑 B：索引 0 在新列表指向 B）。
#[test]
fn test_right_click_menu_no_wrong_item_after_list_change() {
    let (cats, items) = sample_data();
    let (ui, state) = setup_wired_ui(cats, items.clone());
    let first_cat = state.borrow().manager.categories()[0].id.clone();
    state.borrow_mut().current_category_id = first_cat;
    // 右键首条目（全量列表索引 0 = i1），条目菜单打开
    ui.invoke_item_right_clicked(items[0].id.clone().into(), 10.0, 10.0);
    // 菜单打开期间搜索态变化：列表变为仅含次条目 i2，行索引 0 指向 i2
    // 注：不能用 items[1].name（"Notepad++"）——B5 分隔符无关匹配会把 '+'
    // 剥离为 "notepad" 命中 i1，破坏"i1 被过滤"前提；用只含 i2 的片段 "pp"。
    state.borrow_mut().search_query = "pp".into();
    // 点首项 Edit：按 id 查找 i1 不中（已被搜索过滤），不得误开 i2 编辑框
    ui.invoke_menu_item_selected(0);
    assert!(
        state.borrow().edit_dialog.is_none(),
        "被过滤条目的菜单动作不应打开编辑框（防误操作列表当前首项）"
    );
    // 次条目未被误改
    let st = state.borrow();
    let b = st
        .manager
        .all_items()
        .into_iter()
        .find(|i| i.id == items[1].id)
        .expect("次条目应仍存在");
    assert_eq!(b.name, items[1].name, "次条目不得被误操作");
}
