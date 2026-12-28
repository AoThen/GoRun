//! UI 模型同步/刷新（P1-3 自 main.rs 拆出）

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::app_state::{AppState, RunOutcome};
use crate::icon_cache::IconCache;
use crate::localization::Localization;
use crate::model::{Item, RunError, ViewType};
use crate::{CategoryModel, EditDialog, ItemModel, MainWindow};
use slint::ComponentHandle;

// v2 Toast（替代 StatusBar）：右下角浮出，成功 2s / 错误 4s 自动隐藏。
// Timer 单例存 UI 线程 thread_local（与现有 slint::Timer 使用模式一致）。
thread_local! {
    static TOAST_TIMER: Rc<RefCell<slint::Timer>> = Rc::new(RefCell::new(slint::Timer::default()));
}

pub fn show_toast(ui: &MainWindow, msg: impl Into<slint::SharedString>, error: bool) {
    ui.set_toast_message(msg.into());
    ui.set_toast_error(error);
    ui.set_toast_visible(true);
    let weak = ui.as_weak();
    let dur = if error { 4000 } else { 2000 };
    TOAST_TIMER.with(|t| {
        let timer = t.borrow_mut();
        timer.stop();
        timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(dur),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_toast_visible(false);
                }
            },
        );
    });
}

/// H1：图标工作线程的 COM 防御性初始化（镜像 runner.rs resolve_lnk 的
/// COINIT_APARTMENTTHREADED 模式）。当前提取 API（PrivateExtractIconsW/
/// SHGetFileInfoW/GetIconInfo）属 shell32/user32 非 COM 接口，不做初始化
/// 也能工作；此处为未来改用 COM 系 shell API 预留线程模型。初始化失败不
/// 阻断提取（COM 非当前必需），仅跳过配套的 CoUninitialize（须与成功
/// 初始化配对，避免破坏其他线程的 COM 状态）。
#[cfg(windows)]
fn with_com_init(body: impl FnOnce()) {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    body();
    if initialized {
        unsafe { CoUninitialize() };
    }
}

#[cfg(not(windows))]
fn with_com_init(body: impl FnOnce()) {
    body();
}

pub fn spawn_icon_refresh(
    ui: &MainWindow,
    icon_cache: IconCache,
    items: Vec<Item>,
    pending_icon_paths: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
) {
    if items.is_empty() {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        with_com_init(|| {
            // P1：单线程内预收集所有更新，避免每项一次 invoke_from_event_loop
            // 且每次 O(N) 扫描模型（旧实现总复杂度 O(N²)，大分类时卡顿 UI）。
            // L-11：图标解码同样移到本工作线程（原在 invoke 回调/UI 线程逐项
            // 读盘解码），产出 SharedPixelBuffer（Send+Sync）后仅在 UI 线程做
            // 轻量 Image 包装与行更新。
            let mut updates: Vec<(Item, slint::SharedPixelBuffer<slint::Rgba8Pixel>)> = Vec::new();
            let mut persisted: Vec<(String, String)> = Vec::new();
            for item in &items {
                match icon_cache.refresh_icon(item) {
                    crate::icon_cache::IconRefreshOutcome::Success(path, extract_size) => {
                        let path_str = path.to_string_lossy().to_string();
                        // 与背景图同管线（image crate 解码 → RGBA8 → from_rgba8）：
                        // 软件渲染器不绘制 load_from_path 产物，且其 to_rgba8 可能取不到
                        // 像素，导致内存缓存永远无法回填、图标永久空白。
                        match crate::background::decode(&path_str) {
                            Some(decoded) => {
                                // B4：提取上下文尺寸不符（改尺寸后在飞旧任务）
                                // 不入缓存也不上屏；判定用上下文尺寸而非像素尺寸。
                                if icon_cache.store_extracted_image(
                                    item,
                                    decoded.buffer.clone(),
                                    extract_size,
                                ) {
                                    updates.push((item.clone(), decoded.buffer));
                                    persisted.push((item.id.clone(), path_str));
                                }
                            }
                            None => {
                                // 解码失败必须留痕（此前静默降级为空图标，线上无从排查）
                                log::warn!("Failed to decode extracted icon {:?}", path_str);
                            }
                        }
                    }
                    // P1 负缓存：仅"提取本身失败"落盘记录，下次启动不再重复入队提取
                    //（直至手动刷新图标/编辑条目清除），消除坏目标每次启动重复 spawn。
                    // 落盘失败（PersistFailed）属瞬态 I/O，不记失败——磁盘恢复后下次会话自愈。
                    crate::icon_cache::IconRefreshOutcome::ExtractFailed => {
                        icon_cache.record_extract_failure(&item.id);
                    }
                    crate::icon_cache::IconRefreshOutcome::PersistFailed => {
                        log::debug!("Icon persist transient failure (will retry): id={}", item.id);
                    }
                }
            }
            if updates.is_empty() {
                return;
            }
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    // P0：先在事件循环线程登记缓存路径（供 Timer 回写并落盘），
                    // 否则进程重启后图标无从恢复（item_keys 只是内存映射）。
                    if let Ok(mut queue) = pending_icon_paths.lock() {
                        for (id, path) in &persisted {
                            queue.insert(id.clone(), path.clone());
                        }
                    }
                    apply_icon_updates(&ui, updates);
                }
            })
            .ok();
        });
    });
}

/// L-11：磁盘缓存图标后台解码。工作线程读盘+解码（原在 refresh_items_ui 的
/// UI 线程逐项同步解码，大分类首屏一帧以上卡顿），成功回填内存缓存并登记
/// `pending_icon_paths`——房管 Timer 的 persist_cached_icons 随后整表刷新，
/// 此时内存缓存已命中、图标即时上屏（软件渲染器 set_row_data 可能不重绘
/// #13568，整表刷新为既定兜底）。解码失败移除损坏文件并重新提取覆盖
///（对齐 P2-4 损坏缓存自愈语义，不静默降级永久空白）。
fn spawn_icon_decode(
    icon_cache: IconCache,
    jobs: Vec<(Item, String)>,
    pending_icon_paths: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
) {
    if jobs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        with_com_init(|| {
            // 解码任务由 refresh_items_ui（UI 线程）登记；此处**线程启动时**捕获
            // 当前尺寸作比对上下文，近似该批 PNG 的提取尺寸（decode 只回 buffer，
            // 文件名 FNV hash 不含尺寸明文）。若登记后、线程启动前用户改尺寸，
            // 本近似与入库时刻的 expected 相等、旧尺寸 PNG 或误入新键——改尺寸
            // 会清内存缓存并重刷覆盖，残余竞态窗口极小且自愈（判定用提取上下文
            // 尺寸而非像素尺寸）。
            let expected = (crate::icon_cache::current_icon_size() * 2).clamp(48, 256);
            let mut persisted: Vec<(String, String)> = Vec::new();
            for (item, path) in &jobs {
                match crate::background::decode(path) {
                    Some(decoded) => {
                        // B4：提取上下文尺寸不符（改尺寸后在飞旧任务）不入缓存也不上屏
                        if icon_cache.store_extracted_image(item, decoded.buffer.clone(), expected)
                        {
                            persisted.push((item.id.clone(), path.clone()));
                        }
                    }
                    None => {
                        log::warn!("Failed to decode cached icon {:?}, re-extracting", path);
                        let _ = std::fs::remove_file(path);
                        // 缓存损坏自愈：重提取落盘；瞬态/提取失败均不记永久失败
                        //（本条目标记已在 is_extract_failed 兜底防重复入队）。
                        if let crate::icon_cache::IconRefreshOutcome::Success(
                            new_path,
                            extract_size,
                        ) = icon_cache.refresh_icon(item)
                        {
                            if let Some(decoded) =
                                crate::background::decode(&new_path.to_string_lossy())
                            {
                                if icon_cache.store_extracted_image(
                                    item,
                                    decoded.buffer.clone(),
                                    extract_size,
                                ) {
                                    persisted.push((
                                        item.id.clone(),
                                        new_path.to_string_lossy().to_string(),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            if persisted.is_empty() {
                return;
            }
            if let Ok(mut q) = pending_icon_paths.lock() {
                for (id, p) in persisted {
                    q.insert(id, p);
                }
            }
        });
    });
}

/// 在 UI 线程把解码后的图标像素回填到条目模型：按 id 定位命中行，
/// set_row_data 更新（与提取回写同管线，O(N) 单遍）。
fn apply_icon_updates(
    ui: &MainWindow,
    updates: Vec<(Item, slint::SharedPixelBuffer<slint::Rgba8Pixel>)>,
) {
    use slint::Model;
    let model = ui.get_items();
    // 构建 id -> Image 映射做 O(1) 查找，单次遍历模型（O(N)）完成全部更新
    let id_to_img: std::collections::HashMap<&str, slint::Image> = updates
        .iter()
        .map(|(item, buffer)| (item.id.as_str(), slint::Image::from_rgba8(buffer.clone())))
        .collect();
    for i in 0..model.row_count() {
        if let Some(row) = model.row_data(i) {
            if let Some(img) = id_to_img.get(row.id.as_str()) {
                let mut new_row = row;
                new_row.icon_path = img.clone();
                model.set_row_data(i, new_row);
            }
        }
    }
}

/// M4：自定义图标源扩展名门控——与 Cargo image 启用的解码格式
///（png/jpeg/ico/bmp，见 Cargo.toml）严格对齐；未启用格式（gif/webp 等）
/// 解码必失败，不入后台队列，直接走提取兜底避免后台快失败循环。
fn image_source_extension(path: &str) -> bool {
    matches!(
        std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "ico" | "bmp")
    )
}

/// M4：自定义图标源本会话解码是否已失败（会话级防抖，对齐
/// icon_extract_attempted 语义）：失败项不再重复入队，避免每轮刷新反复
/// spawn 快失败线程。
fn is_custom_decode_failed(
    failed: &std::sync::Mutex<std::collections::HashSet<String>>,
    item_id: &str,
) -> bool {
    failed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(item_id)
}

/// M4：自定义图标源后台解码。工作线程解码用户图标源（png/jpg/ico/bmp），
/// 成功后回填内存缓存并经事件循环更新命中行。**不**写 pending_icon_paths/
/// cachedIcon——用户源路径不是 icons/ 目录缓存键路径，入 cachedIcon 违反
/// 启动键校验语义且污染配置。解码失败记入会话防抖集合（清除点：手动刷新
/// 图标、编辑条目、改图标尺寸——与提取防抖同清除点）。
fn spawn_custom_icon_decode(
    ui_weak: slint::Weak<MainWindow>,
    icon_cache: IconCache,
    failed: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    jobs: Vec<Item>,
) {
    if jobs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        with_com_init(|| {
            let mut updates: Vec<(Item, slint::SharedPixelBuffer<slint::Rgba8Pixel>)> = Vec::new();
            for item in &jobs {
                match crate::background::decode(&item.icon_path) {
                    Some(decoded) => {
                        icon_cache.store_image(item, decoded.buffer.clone());
                        updates.push((item.clone(), decoded.buffer));
                    }
                    None => {
                        log::warn!("Failed to decode custom icon source {:?}", item.icon_path);
                        failed
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(item.id.clone());
                    }
                }
            }
            if updates.is_empty() {
                return;
            }
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak.upgrade() {
                    apply_icon_updates(&ui, updates);
                }
            })
            .ok();
        });
    });
}

/// 预热候选谓词（可测）：仅"磁盘缓存为唯一像素来源"的条目才预热——
/// 无自定义源（icon_path 空）或非门控格式源（exe/dll/gif 等，刷新路径同样
/// 只走磁盘缓存/提取）。门控格式自定义源（png/jpg/ico/bmp）属自定义解码
/// 队列领域：其磁盘缓存文件可能是上一会话源解码失败时的提取兜底产物，
/// 若预热解码它再回填，会与自定义解码线程回填的源图像同键异内容竞争
/// （后写者胜，旧提取图标"粘住"显示），必须排除。
fn warm_up_candidate(item: &Item) -> bool {
    item.icon_path.is_empty() || !image_source_extension(&item.icon_path)
}

/// 启动图标预热（仅 decode 回填，不做提取）：后台线程对全部条目中
/// "内存缓存未命中但磁盘缓存已存在"的项解码并回填内存缓存——用户切到任意
/// 分类时直接命中内存缓存即时显示图标，避免首次切换时"占位空白→图标逐张
/// 浮现"的异步解码过程。
///
/// 设计取舍：
/// - 只做 decode 回填、不做提取：切换卡顿主因是"磁盘缓存已落盘但未解码入
///   内存"（正常使用过一轮后绝大多数条目满足）；无磁盘缓存的条目（新增/
///   坏目标）由 P1 负缓存 + 会话防抖管理，首次切到时经提取队列一次性触发，
///   行为与现状一致；
/// - 不引用 AppState/UI（IconCache Clone 跨线程），不触碰跨线程防抖集合
///   （icon_extract_attempted 非 Arc）；
/// - 候选经 warm_up_candidate 过滤掉门控自定义源后，剩余条目与刷新路径
///   （display_fallback_cache）解码的是同一磁盘文件，重复解码幂等（同文件
///   同像素），无同键异内容竞争；
/// - 损坏缓存的自愈（移除+重提取）复用 spawn_icon_decode 既有语义；解码成功
///   登记 pending_icon_paths，由周期 Timer 的 persist_cached_icons 消费回写
///   cachedIcon 并整表刷新点亮当前视图。
pub fn spawn_warm_up_icons(
    icon_cache: IconCache,
    items: Vec<Item>,
    pending_icon_paths: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
) {
    if items.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        // 候选收集在后台线程做（含 fallback_cache_path 的 stat）——UI 线程
        // 启动时仅登记任务，避免网络盘大量 stat 阻塞首屏。
        let jobs: Vec<(Item, String)> = items
            .iter()
            .filter(|item| warm_up_candidate(item) && icon_cache.cached_image(item).is_none())
            .filter_map(|item| fallback_cache_path(&icon_cache, item).map(|p| (item.clone(), p)))
            .collect();
        log::info!(
            "Icon warm-up: {} candidate decode job(s) of {} total item(s)",
            jobs.len(),
            items.len()
        );
        spawn_icon_decode(icon_cache, jobs, pending_icon_paths);
    });
}

/// 把后台提取出的图标缓存路径回写到项目模型并落盘（P0）。
/// 必须调用方持有主线程状态；提取线程只负责产出路径，写模型留在事件循环内。
/// 有回写时整表重建条目模型：软件渲染器对 set_row_data 的图片更新可能不重绘
/// （slint ImageCacheMixin 缺陷族 #13568），全量刷新保证异步提取后图标必现。
pub fn persist_cached_icons(
    ui: &MainWindow,
    slot: &std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
    state: &Rc<RefCell<AppState>>,
) {
    let updates: Vec<(String, String)> = {
        // 锁恢复说明：pending_icon_paths 为可丢弃可重建的待回写缓存，锁内只做
        // is_empty/drain、不会 panic；中毒仅在极端情况发生。into_inner 恢复后
        // 可能半更新，但下次保存会按需覆盖，风险可忽略（丢弃重建收益为负）。
        let mut map = match slot.lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        if map.is_empty() {
            return;
        }
        map.drain().collect()
    };
    let (changed, cat_id, query) = {
        let mut st = state.borrow_mut();
        let mut changed = false;
        for (item_id, path) in updates {
            if st.manager.set_cached_icon(&item_id, &path) {
                changed = true;
            }
            // P1-2/L-11：提取/解码成功并回写 → 清除会话防抖标记（无论
            // cached_icon 是否变化——解码回填路径 cached_icon 可能本就一致），
            // 日后缓存文件再损坏时允许重新触发提取。
            let mut attempted = st
                .icon_extract_attempted
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let _ = attempted.remove(&item_id);
            // P1 负缓存：提取/解码成功并回写 → 清除跨会话失败标记
            st.icon_cache.clear_extract_failure(&item_id);
        }
        if changed {
            st.save_if_modified();
        }
        (
            changed,
            st.current_category_id.clone(),
            st.search_query.clone(),
        )
    };
    // L-11：即使 cached_icon 未变化（重启后解码回填场景）也须整表刷新——
    // 内存缓存刚由解码线程回填，刷新时走内存命中即时上屏（#13568 兜底）
    refresh_items_ui(ui, &state.borrow(), &cat_id, &query);
}

/// 将 RunError 映射为本地化错误文案（P1-4：显示处本地化，替代 runner 内硬编码中文）
pub fn run_error_text(loc: &Rc<RefCell<Localization>>, error: &RunError) -> String {
    let key = match error {
        RunError::None => "Err_None",
        RunError::FileNotFound => "Err_FileNotFound",
        RunError::PathNotFound => "Err_PathNotFound",
        RunError::AccessDenied => "Err_AccessDenied",
        RunError::OutOfMemory => "Err_OutOfMemory",
        RunError::DllNotFound => "Err_DllNotFound",
        RunError::Cancelled => "Err_Cancelled",
        RunError::UnsafeSearchParam => "Err_UnsafeSearchParam",
        RunError::EmptyTarget => "Err_EmptyTarget",
        RunError::Unknown => "Err_Unknown",
    };
    loc.borrow().tr(key).to_string()
}

/// 异步启动条目（M-5）：ShellExecute 移出 UI 线程，避免慢速目标（网络盘/U 盘）
/// 或 UAC 提权弹窗期间冻结界面。结果写入 `pending_run_results` 队列，由 UI 线程
/// 的房管 Timer 经 `drain_run_results` 消费：成功回写运行计数并标脏软保存，
/// 失败弹本地化错误 Toast（文案需 loc，只能在 UI 线程组装）。
pub fn run_item_async(state: &Rc<RefCell<AppState>>, item: Item, search_query: String) {
    let outcomes = state.borrow().pending_run_results.clone();
    // spawn 失败兜底仍需 id/name（item 将被 move 进线程闭包），提前克隆
    let item_id = item.id.clone();
    let item_name = item.name.clone();
    let spawn = std::thread::Builder::new()
        .name("item-run".to_string())
        .spawn(move || {
            // P0-1：勾选"管理员运行"的项目直接走提权路径（勾选即意图，弹 UAC）。
            // 网页类目标（http/https/ftp/steam/mailto）无本地可执行体，runas 提权
            // verb 对其无效——右键菜单已拦截，此处兜住"编辑对话框勾选/导入配置
            // 残留标志"路径：忽略 run_as_admin 直接普通打开（行为与右键一致）。
            let result = if item.run_as_admin && !crate::runner::is_url(&item.target) {
                crate::runner::run_as_admin(&item, &search_query)
            } else {
                if item.run_as_admin && crate::runner::is_url(&item.target) {
                    log::warn!(
                        "Ignore run_as_admin for URL target ({}): {}",
                        item.name,
                        item.target
                    );
                }
                crate::runner::run(&item, &search_query)
            };
            if result.success {
                log::info!("Launched: {}", item.name);
            } else {
                log::error!("Failed to launch {}: {}", item.name, result.error_message);
            }
            if let Ok(mut q) = outcomes.lock() {
                q.push(RunOutcome {
                    item_id: item.id,
                    item_name: item.name,
                    success: result.success,
                    error: result.error,
                });
            }
        });
    if let Err(e) = spawn {
        // 线程创建失败（极端）：与同步路径失败同口径提示
        log::error!("Failed to spawn run thread: {}", e);
        if let Ok(mut q) = state.borrow().pending_run_results.lock() {
            q.push(RunOutcome {
                item_id,
                item_name,
                success: false,
                error: crate::model::RunError::Unknown,
            });
        }
    }
}

/// 解析渲染快照中索引对应的条目（与屏幕显示一一对应）。搜索防抖窗口内
/// `search_query` 已变化而列表未重建，按最新查询现算会把"非所见条目"解析为
/// 点击目标；统一走快照保证所见即所启。快照为空（尚未渲染）时回退现算兜底。
pub fn rendered_item_at(state: &Rc<RefCell<AppState>>, index: i32) -> Option<Item> {
    let st = state.borrow();
    if let Some(item) = st.rendered_items.borrow().get(index as usize) {
        return Some(item.clone());
    }
    // 兜底：理论上 refresh_items_ui 先于任何点击/回车执行（启动即渲染），
    // 快照不应为空；防御性现算保持旧行为。
    let items = if st.search_query.is_empty() {
        st.manager.items(&st.current_category_id)
    } else {
        st.manager.search_items(&st.search_query)
    };
    items.get(index as usize).cloned()
}

/// 运行指定索引的项目（单击/回车共用）；按渲染快照取项（所见即所启）。
/// 仅负责取项与投递，实际启动异步执行（run_item_async）。
pub fn run_item_at_index(state: &Rc<RefCell<AppState>>, index: i32) {
    let item = match rendered_item_at(state, index) {
        Some(it) => it,
        None => return,
    };
    // %so% 展开须用"所见"查询（渲染快照），而非最新输入。
    let search_query = state.borrow().rendered_query.borrow().clone();
    run_item_async(state, item, search_query);
}

/// F8/4.1：按 item_id 运行条目（条目级全局热键触发）。搜索参数为空（热键无搜索语境）。
pub fn run_item_by_id(state: &Rc<RefCell<AppState>>, item_id: &str) {
    let item = {
        let st = state.borrow();
        st.manager
            .all_items()
            .iter()
            .find(|i| i.id == item_id)
            .cloned()
    };
    let item = match item {
        Some(i) => i,
        None => {
            log::warn!("Item hotkey: item {} not found", item_id);
            return;
        }
    };
    run_item_async(state, item, String::new());
}

/// 消费异步启动结果队列（UI 线程调用，M-5/M-4 共用）：
/// 成功项回写运行计数并标脏软保存（实际落盘由 flush_soft_if_due 去抖执行），
/// 同时置位 run_count_dirty 供主 Timer 在常用优先态下重建条目模型；
/// 失败项原样返回，由调用方用 loc 组装文案提示。
pub fn drain_run_results(state: &Rc<RefCell<AppState>>) -> Vec<RunOutcome> {
    let outcomes = state.borrow().pending_run_results.clone();
    let drained: Vec<RunOutcome> = match outcomes.lock() {
        Ok(mut q) => q.drain(..).collect(),
        Err(e) => e.into_inner().drain(..).collect(),
    };
    if drained.is_empty() {
        return drained;
    }
    let mut st = state.borrow_mut();
    for r in &drained {
        if r.success {
            st.manager.increment_run_count(&r.item_id);
            st.save_soft();
            // 统一置位（主 Timer 与 run_all 完成回调两条 drain 路径均覆盖）；
            // 消费方按搜索态/可见性决定是否真正重建模型。
            st.run_count_dirty = true;
        }
    }
    drained
}

/// 启动时恢复背景图（设置页 V1）：extra_config 有效图片 → 载入铺底；
/// 路径失效/解码失败 → 降级纯色并清除失效键（不阻断启动）。
/// 暗化遮罩（background_dim_enabled/background_dim）随同恢复。
pub fn restore_background_image(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    let (bg_path, dim_enabled, dim_percent) = {
        let st = state.borrow();
        let cfg = st.manager.config();
        (
            cfg.extra_config.get("background_image").cloned(),
            cfg.extra_config
                .get("background_dim_enabled")
                .map(|v| v == "1"),
            cfg.extra_config
                .get("background_dim")
                .and_then(|v| v.parse::<f32>().ok()),
        )
    };
    if let Some(path) = bg_path {
        match crate::background::decode(&path) {
            Some(decoded) => {
                ui.set_bg_image(slint::Image::from_rgba8(decoded.buffer));
                ui.set_has_bg_image(true);
            }
            None => {
                log::warn!("Background restore failed, fallback to solid: {}", path);
                let mut st = state.borrow_mut();
                st.manager
                    .config_mut()
                    .extra_config
                    .remove("background_image");
                st.save_if_modified();
            }
        }
    }
    if let Some(v) = dim_enabled {
        ui.set_bg_dim_enabled(v);
    }
    if let Some(p) = dim_percent {
        ui.set_bg_dim((p / 100.0).clamp(0.0, 1.0));
    }
}

pub fn refresh_items_ui(ui: &MainWindow, state: &AppState, category_id: &str, query: &str) {
    let items = if query.is_empty() {
        state.manager.items(category_id)
    } else {
        state.manager.search_items(query)
    };
    // 渲染快照：点击/回车按此解析（与屏幕列表一一对应），杜绝搜索防抖
    // 窗口/run_count 漂移/运行全部重排空窗下的"显示≠取项"错位启动。
    *state.rendered_items.borrow_mut() = items.clone();
    *state.rendered_query.borrow_mut() = query.to_string();

    let mut pending: Vec<Item> = Vec::new();
    // L-11：磁盘缓存解码任务队列（后台线程解码，UI 线程只显示占位）
    let mut decode_jobs: Vec<(Item, String)> = Vec::new();
    // M4：自定义图标源解码任务队列（后台线程解码用户源，UI 线程只显示占位）
    let mut custom_decode_jobs: Vec<Item> = Vec::new();
    let ui_items: Vec<ItemModel> = items
        .iter()
        .map(|item| {
            // P1-2 统一图标决策链：
            // 1) 内存像素缓存命中（本会话提取线程回写/此前解码）→ 直接显示；
            // 2) 自定义图标源为门控格式（png/jpg/...）→ 后台解码显示源本身（最保真；
            //    手改 iconPath 也不会被 stale 缓存遮挡——缓存键含 iconPath 自动失效）；
            // 3) 源非门控格式（exe/dll/gif 等）或无自定义源 → 按键取磁盘缓存
            //    （restored 键校验 / get 键命中），解码入后台队列（L-11）；
            // 4) 缓存缺失或损坏 → 入异步提取队列（会话级防抖），本次显示空白。
            let image = if let Some(buffer) = state.icon_cache.cached_image(item) {
                slint::Image::from_rgba8(buffer)
            } else if !item.icon_path.is_empty() && image_source_extension(&item.icon_path) {
                if is_custom_decode_failed(&state.icon_custom_decode_failed, &item.id) {
                    // M4：本会话解码已失败（损坏源/慢速网络盘）：不再每轮
                    // 同步重试，直接走提取兜底；可经右键"刷新图标"清除标记后重试。
                    display_fallback_cache(state, item, &mut pending, &mut decode_jobs)
                } else {
                    // M4：自定义图标源后台解码（UI 线程仅登记任务、显示占位），
                    // 避免网络盘/大图阻塞首屏。不写 cachedIcon——用户源路径
                    // 不是 icons/ 目录缓存键路径，入 cachedIcon 违反启动键校验
                    // 语义且污染配置；解码完成经事件循环回填内存缓存并更新行。
                    custom_decode_jobs.push(item.clone());
                    slint::Image::default()
                }
            } else {
                // M4：非门控格式自定义源（exe/dll/gif/webp/无扩展名等）或无自定义源：
                // 直接走磁盘缓存/提取兜底。image crate 仅启用 png/jpeg/ico/bmp，
                // 此类源解码必失败（仅"无扩展名且内容为图像"的极罕见源退化为
                // 提取兜底图标），且 exe/dll 图标本就靠提取路径获取——不再在 UI
                // 线程同步尝试 background::decode（文件 I/O + 格式猜测且无会话防抖，
                // 每次切换分类/搜索刷新/整表刷新都对每条此类条目重复读文件，
                // 网络盘直接卡 UI）。
                display_fallback_cache(state, item, &mut pending, &mut decode_jobs)
            };
            ItemModel {
                id: item.id.clone().into(),
                name: item.name.clone().into(),
                target: item.target.clone().into(),
                icon_path: image,
                search_active: !query.is_empty(),
            }
        })
        .collect();

    // P2-6：整表重建（slint #13568 workaround）会重置滚动位置。条目数不变时
    // （图标回写等触发的重建）恢复滚动偏移，避免浏览中"列表跳回顶部"；
    // 条目数变化（换分类/搜索/增删）视为正常回到顶部。
    // 已知边界：换分类/搜索前后条目数恰相等时也会继承旧滚动位置（Flickable
    // 按新内容高度钳位，无崩溃），体验可接受，换取实现最简。
    {
        use slint::Model;
        let had_rows = ui.get_items().row_count();
        let scroll_y = ui.get_item_scroll_y();
        let row_count = ui_items.len();
        let model = Rc::new(slint::VecModel::from(ui_items));
        ui.set_items(model.into());
        if row_count == had_rows {
            ui.set_item_scroll_y(scroll_y);
        }
    }

    if !pending.is_empty() {
        spawn_icon_refresh(
            ui,
            state.icon_cache.clone(),
            pending,
            state.pending_icon_paths.clone(),
        );
    }
    if !decode_jobs.is_empty() {
        spawn_icon_decode(state.icon_cache.clone(), decode_jobs, state.pending_icon_paths.clone());
    }
    if !custom_decode_jobs.is_empty() {
        spawn_custom_icon_decode(
            ui.as_weak(),
            state.icon_cache.clone(),
            state.icon_custom_decode_failed.clone(),
            custom_decode_jobs,
        );
    }
}

/// P1-2 兜底链（决策逻辑独立于渲染，可单测）：按键定位磁盘缓存路径。
/// 优先级：cachedIcon 落盘恢复（restored_icon_path 已含键校验）→ 重算键缓存命中。
fn fallback_cache_path(cache: &IconCache, item: &Item) -> Option<String> {
    cache
        .restored_icon_path(item)
        .or_else(|| cache.get_icon_path(item))
        .map(|p| p.to_string_lossy().into_owned())
}

/// P1-2：从兜底缓存定位图标；缓存缺失入异步提取队列（会话级防抖），
/// 缓存存在则入后台解码队列（L-11，本次显示占位、解码完成后整表刷新上屏）。
fn display_fallback_cache(
    state: &AppState,
    item: &Item,
    pending: &mut Vec<Item>,
    decode_jobs: &mut Vec<(Item, String)>,
) -> slint::Image {
    match fallback_cache_path(&state.icon_cache, item) {
        Some(p) => {
            // L-11：解码移出 UI 线程——入后台解码队列；损坏缓存的自愈
            //（移除+重提取）由解码工作线程处理（spawn_icon_decode）
            decode_jobs.push((item.clone(), p));
            slint::Image::default()
        }
        None => {
            // 诊断：无自定义图标且无缓存来源，交由异步提取队列兜底
            // （线上排查"拖入/显示无图标"的关键留痕）
            log::debug!(
                "Icon source none (pending extract): id={}, name={}",
                item.id,
                item.name
            );
            queue_extraction(state, item, pending);
            slint::Image::default()
        }
    }
}

/// P1-2 会话级提取防抖：同一 item 本会话仅自动入队一次（提取失败/无源
/// 不再每次刷新重复 spawn 提取线程）；标记清除点：提取成功回写
/// （persist_cached_icons）、编辑条目（handlers）、手动刷新（handlers）。
fn queue_extraction(state: &AppState, item: &Item, pending: &mut Vec<Item>) {
    // P1 负缓存（跨会话）：已记录提取失败的条目不再自动入队，直至
    // 手动刷新图标/编辑条目清除标记。置于会话防抖之前（命中即跳过，省锁）。
    if state.icon_cache.is_extract_failed(&item.id) {
        return;
    }
    queue_extraction_marked(&state.icon_extract_attempted, item, pending);
}

/// 防抖核心（可测）：首次入队并打标返回 true；已打标（本会话已尝试）
/// 不再入队返回 false。
fn queue_extraction_marked(
    attempted: &std::sync::Mutex<std::collections::HashSet<String>>,
    item: &Item,
    pending: &mut Vec<Item>,
) -> bool {
    let mut m = attempted.lock().unwrap_or_else(|e| e.into_inner());
    if m.insert(item.id.clone()) {
        pending.push(item.clone());
        true
    } else {
        false
    }
}

pub fn set_edit_dialog_texts(dlg: &EditDialog, loc: &Rc<RefCell<Localization>>) {
    let lb = loc.borrow();
    dlg.set_title_text(lb.tr("Title_EditItem").into());
    dlg.set_label_name(format!("{}:", lb.tr("STR_Name")).into());
    dlg.set_label_target(format!("{}:", lb.tr("STR_Target")).into());
    dlg.set_label_arguments(format!("{}:", lb.tr("STR_Arguments")).into());
    dlg.set_label_directory(format!("{}:", lb.tr("STR_WorkDir")).into());
    dlg.set_label_icon_path(format!("{}:", lb.tr("STR_IconPath")).into());
    dlg.set_label_icon_index(format!("{}:", lb.tr("STR_IconIndex")).into());
    dlg.set_label_keywords(format!("{}:", lb.tr("STR_Keywords")).into());
    dlg.set_label_remark(format!("{}:", lb.tr("STR_Remark")).into());
    dlg.set_label_hotkey(format!("{}:", lb.tr("STR_HotKey")).into());
    dlg.set_label_category(format!("{}:", lb.tr("STR_Category")).into());
    dlg.set_browse_text(format!("{}...", lb.tr("Btn_Browse")).into());
    dlg.set_run_as_admin_text(lb.tr("STR_RunAsAdmin").into());
    dlg.set_save_text(lb.tr("Btn_Save").into());
    dlg.set_cancel_text(lb.tr("Btn_Cancel").into());
}

/// 浏览选择目标后自动回填工作目录（新建时同时填名称）。
pub fn fill_from_target(d: &EditDialog, path: &str, overwrite_name: bool) {
    let p = PathBuf::from(path);
    if let Some(parent) = p.parent() {
        let dir = parent.to_string_lossy().to_string();
        if !dir.is_empty() {
            d.set_item_working_dir(dir.into());
        }
    }
    if overwrite_name {
        let name = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if !name.is_empty() {
            d.set_item_name(name.into());
        }
    }
}

/// 重建分类侧边栏模型并写回 UI。
pub fn refresh_categories_ui(ui: &MainWindow, state: &AppState) {
    let categories: Vec<CategoryModel> = state
        .manager
        .categories()
        .iter()
        .map(|c| CategoryModel {
            id: c.id.clone().into(),
            name: c.name.clone().into(),
            count: state.manager.items(&c.id).len() as i32,
        })
        .collect();
    ui.set_categories(Rc::new(slint::VecModel::from(categories)).into());
    // 侧栏选中态与当前分类保持同步（键盘/程序化变更后刷新）
    if let Some(idx) = state
        .manager
        .categories()
        .iter()
        .position(|c| c.id == state.current_category_id)
    {
        ui.set_sidebar_selected_index(idx as i32);
    }
}

/// 统一"切换当前分类"入口（H-1/H-2 修复）：同步 current_category_id、
/// 侧栏选中态、视图模式，并按 `keep_search` 处理搜索态。
/// - `keep_search=true`（侧栏点击/滚轮切页）：保留 `search_query`，列表继续
///   显示全局搜索结果，与 `run_item_at_index` 的取项集合保持一致（索引不错位）；
/// - `keep_search=false`（导入配置/新建分类等"数据集已更换"场景）：清空搜索态
///   并同步搜索框文本，界面显示新分类全量条目——保证"显示集合 ≡ 运行取项集合"，
///   杜绝"点 A 却启动 B"的索引错位。
pub fn switch_category(
    ui: &MainWindow,
    state: &Rc<RefCell<AppState>>,
    cat_id: &str,
    keep_search: bool,
) {
    let (is_icon, sidebar_idx, query) = {
        let mut st = state.borrow_mut();
        st.current_category_id = cat_id.to_string();
        if !keep_search {
            st.search_query.clear();
        }
        let sidebar_idx = st
            .manager
            .categories()
            .iter()
            .position(|c| c.id == cat_id)
            .map(|i| i as i32);
        let is_icon = st
            .manager
            .categories()
            .iter()
            .find(|c| c.id == cat_id)
            .map(|c| matches!(c.view_type, ViewType::Icon))
            .unwrap_or(false);
        (is_icon, sidebar_idx, st.search_query.clone())
    };
    if let Some(idx) = sidebar_idx {
        ui.set_sidebar_selected_index(idx);
    }
    ui.set_is_icon_view(is_icon);
    if !keep_search {
        ui.set_search_text("".into());
    }
    refresh_items_ui(ui, &state.borrow(), cat_id, &query);
}

/// 清空搜索态并刷新当前分类全量条目（Esc 等"离开搜索态"路径共用）。
pub fn clear_search_and_refresh(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    ui.set_search_text("".into());
    state.borrow_mut().search_query.clear();
    let cat_id = state.borrow().current_category_id.clone();
    refresh_items_ui(ui, &state.borrow(), &cat_id, "");
}

/// F8/4.1：同步条目级全局热键——收集所有非空 item.hotkey，重注册到 ItemHotkeyManager。
/// 条目增删改/导入后调用；空列表时注销全部（无条目热键）。
/// 返回注册失败的热键串列表（空 = 全部成功），供调用方向用户反馈冲突。
pub fn sync_item_hotkeys(state: &AppState) -> Vec<String> {
    let hotkeys: Vec<(String, String)> = state
        .manager
        .all_items()
        .iter()
        .filter(|i| !i.hotkey.trim().is_empty())
        .map(|i| (i.id.clone(), i.hotkey.clone()))
        .collect();
    let tx = state.item_hotkey_tx.clone();
    let failed = state
        .item_hotkey_mgr
        .borrow_mut()
        .register_all(&hotkeys, tx);
    if !failed.is_empty() {
        log::warn!("Item hotkey registration failed for: {}", failed.join(", "));
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_error_text_maps_each_error_to_localized_key() {
        let loc = Rc::new(RefCell::new(Localization::new("zh-CN")));
        assert_eq!(run_error_text(&loc, &RunError::None), "成功");
        assert_eq!(
            run_error_text(&loc, &RunError::FileNotFound),
            "找不到指定的文件"
        );
        assert_eq!(
            run_error_text(&loc, &RunError::PathNotFound),
            "找不到指定的路径"
        );
        assert_eq!(run_error_text(&loc, &RunError::AccessDenied), "访问被拒绝");
        assert_eq!(run_error_text(&loc, &RunError::OutOfMemory), "内存不足");
        assert_eq!(
            run_error_text(&loc, &RunError::DllNotFound),
            "找不到指定的 DLL 文件"
        );
        assert_eq!(run_error_text(&loc, &RunError::Cancelled), "已取消提权请求");
        assert_eq!(
            run_error_text(&loc, &RunError::UnsafeSearchParam),
            "搜索参数含不安全命令字符，已拒绝执行"
        );
        assert_eq!(
            run_error_text(&loc, &RunError::EmptyTarget),
            "目标为空，请先编辑该条目设置目标"
        );
        assert_eq!(run_error_text(&loc, &RunError::Unknown), "未知错误");
    }

    #[test]
    fn test_fallback_cache_path_hit_and_miss() {
        let cache = crate::icon_cache::IconCache::new();
        let item = Item {
            id: "fb1".into(),
            ..Default::default()
        };
        let p = cache.cache_path(&item);
        let _ = std::fs::remove_file(&p); // 自愈清理：上次运行中断残留不影响本测试
        // 无缓存文件 → None
        assert!(fallback_cache_path(&cache, &item).is_none());
        // 键文件落盘（模拟提取成功）→ 命中
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"png").unwrap();
        assert_eq!(
            fallback_cache_path(&cache, &item),
            Some(p.to_string_lossy().into_owned())
        );
        // 删除后恢复 None
        cache.delete_cache(&item);
        assert!(fallback_cache_path(&cache, &item).is_none());
    }

    #[test]
    fn test_fallback_cache_path_stale_cached_icon_falls_back_to_key() {
        // stale cachedIcon（旧键路径）被键校验拒绝后，落回新键缓存命中
        let cache = crate::icon_cache::IconCache::new();
        let mut item = Item {
            id: "fb2".into(),
            ..Default::default()
        };
        let p = cache.cache_path(&item);
        let _ = std::fs::remove_file(&p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"png").unwrap();
        // 手改 target 前的旧键路径残留于 cachedIcon（键校验必拒绝）
        item.cached_icon = "C:\\stale\\old_key.png".into();
        let got = fallback_cache_path(&cache, &item).expect("应命中重算键缓存");
        assert_eq!(got, p.to_string_lossy());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn test_queue_extraction_session_debounce() {
        let attempted: std::sync::Mutex<std::collections::HashSet<String>> =
            std::sync::Mutex::new(std::collections::HashSet::new());
        let mut pending: Vec<Item> = Vec::new();
        let item = Item {
            id: "q1".into(),
            ..Default::default()
        };
        // 首次入队并打标
        assert!(queue_extraction_marked(&attempted, &item, &mut pending));
        assert_eq!(pending.len(), 1);
        // 会话内第二次被防抖
        assert!(!queue_extraction_marked(&attempted, &item, &mut pending));
        assert_eq!(pending.len(), 1);
        // 清除标记（模拟回写成功/手动刷新）后可再入队
        attempted.lock().unwrap().remove("q1");
        assert!(queue_extraction_marked(&attempted, &item, &mut pending));
        assert_eq!(pending.len(), 2);
    }

    /// M4：自定义图标源扩展名门控——与 Cargo image 启用格式（png/jpeg/ico/bmp）
    /// 严格对齐；未启用格式不入后台解码队列（走提取兜底）。
    #[test]
    fn test_image_source_extension_gate() {
        assert!(image_source_extension("C:\\pics\\a.png"));
        assert!(image_source_extension("C:\\pics\\a.JPG"));
        assert!(image_source_extension("C:\\pics\\a.jpeg"));
        assert!(image_source_extension("C:\\pics\\a.ico"));
        assert!(image_source_extension("C:\\pics\\a.bmp"));
        assert!(image_source_extension("/home/u/pics/a.png"));
        // 未启用格式/非图像源/无扩展名/空路径 → 不门控（走提取兜底）
        assert!(!image_source_extension("C:\\app\\a.exe"));
        assert!(!image_source_extension("C:\\pics\\a.gif"));
        assert!(!image_source_extension("C:\\pics\\a.webp"));
        assert!(!image_source_extension("C:\\pics\\noext"));
        assert!(!image_source_extension(""));
    }

    /// 预热候选谓词：门控格式自定义源被排除（其解码属自定义解码队列领域，
    /// 预热解码磁盘缓存会与其同键异内容竞争）；无源/非门控源是候选。
    #[test]
    fn test_warm_up_candidate() {
        let mut item = Item {
            id: "w1".into(),
            ..Default::default()
        };
        assert!(warm_up_candidate(&item), "无自定义源 → 候选");
        item.icon_path = "C:\\app\\a.exe".into();
        assert!(warm_up_candidate(&item), "非门控源（exe）→ 候选");
        item.icon_path = "C:\\pics\\a.gif".into();
        assert!(warm_up_candidate(&item), "未启用格式（gif）→ 候选");
        item.icon_path = "C:\\pics\\noext".into();
        assert!(warm_up_candidate(&item), "无扩展名 → 候选（刷新路径同样只走磁盘缓存/提取）");
        item.icon_path = "C:\\pics\\a.png".into();
        assert!(!warm_up_candidate(&item), "门控源（png）排除，避免同键异内容竞争");
    }
}
