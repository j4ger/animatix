use super::*;

struct PresetRegions {
    left: (f32, f32, f32),
    bottom: (f32, f32, f32),
}

fn preset_regions(preset: LayoutPreset) -> PresetRegions {
    use metrics::*;
    match preset {
        LayoutPreset::Animate => PresetRegions {
            left: (LEFT_RATIO, LEFT_MIN, LEFT_MAX),
            bottom: (0.08, 72.0, 150.0),
        },
        LayoutPreset::Code => PresetRegions {
            left: (0.14, 170.0, 290.0),
            bottom: (0.08, 72.0, 140.0),
        },
    }
}

fn clamp_ratio(ratio: f32, available: f32, min: f32, max: f32) -> f32 {
    (ratio * available).clamp(min, max)
}

pub(crate) fn build_tree_for(preset: LayoutPreset, width: f32, height: f32) -> Tree<WorkspaceTab> {
    let mut tiles = Tiles::default();
    let sidebar = tiles.insert_pane(WorkspaceTab::Sidebar);
    let preview = tiles.insert_pane(WorkspaceTab::Preview);
    let code = tiles.insert_pane(WorkspaceTab::Code);
    let inspector = tiles.insert_pane(WorkspaceTab::Inspector);
    let timeline = tiles.insert_pane(WorkspaceTab::Timeline);
    let top = tiles.insert_container(Linear::new(
        LinearDir::Horizontal,
        vec![sidebar, code, preview, inspector],
    ));
    let root = tiles.insert_container(Linear::new(LinearDir::Vertical, vec![top, timeline]));
    let mut tree = Tree::new(egui::Id::unique("workspace"), root, tiles);
    tree.set_visible(inspector, false);
    apply_layout_preset(&mut tree, preset, width, height);
    tree
}

pub(crate) fn default_tree() -> Tree<WorkspaceTab> {
    build_tree_for(
        LayoutPreset::Animate,
        INITIAL_WINDOW_SIZE.0 as f32,
        INITIAL_WINDOW_SIZE.1 as f32,
    )
}

pub(crate) fn apply_layout_preset(
    tree: &mut Tree<WorkspaceTab>,
    preset: LayoutPreset,
    width: f32,
    height: f32,
) -> bool {
    for tab in [
        WorkspaceTab::Sidebar,
        WorkspaceTab::Preview,
        WorkspaceTab::Timeline,
    ] {
        if !set_pane_visible(tree, tab, true) {
            return false;
        }
    }
    if !show_timeline(tree)
        || !set_pane_visible(tree, WorkspaceTab::Code, preset == LayoutPreset::Code)
    {
        return false;
    }
    let regions = preset_regions(preset);
    let left = clamp_ratio(regions.left.0, width, regions.left.1, regions.left.2);
    let editor = (width * 0.44).clamp(300.0, 740.0);
    let detail = (width * 0.21).clamp(224.0, 390.0);
    let preview = (width
        - left
        - if preset == LayoutPreset::Code {
            editor
        } else {
            0.0
        }
        - if detail_visible(tree) { detail } else { 0.0 })
    .max(metrics::PREVIEW_MIN);
    set_horizontal_shares(tree, [left, editor, preview, detail]);
    let dock_h = (height - VERTICAL_CHROME).max(1.0);
    let bottom = clamp_ratio(regions.bottom.0, dock_h, regions.bottom.1, regions.bottom.2);
    set_vertical_shares(tree, dock_h, bottom, false);
    true
}

const TOP_TABS: [WorkspaceTab; 4] = [
    WorkspaceTab::Sidebar,
    WorkspaceTab::Code,
    WorkspaceTab::Preview,
    WorkspaceTab::Inspector,
];

/// Some custom dock arrangements intentionally aren't a single horizontal split.
fn top_split(tree: &Tree<WorkspaceTab>) -> Option<(TileId, [TileId; 4])> {
    let [sidebar, editor, preview, inspector] = TOP_TABS.map(|tab| tree.tiles.find_pane(&tab));
    let panes = [sidebar?, editor?, preview?, inspector?];
    let parent = tree.tiles.parent_of(panes[0])?;
    let Container::Linear(linear) = tree.tiles.get_container(parent)? else {
        return None;
    };
    (linear.dir == LinearDir::Horizontal
        && panes.iter().all(|&pane| linear.children.contains(&pane)))
    .then_some((parent, panes))
}

fn set_horizontal_shares(tree: &mut Tree<WorkspaceTab>, widths: [f32; 4]) {
    if let Some((parent, panes)) = top_split(tree)
        && let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(parent)
    {
        for (pane, width) in panes.into_iter().zip(widths) {
            linear.shares.set_share(pane, width.max(1.0));
        }
    }
}

pub(crate) fn enforce_layout_bounds(
    tree: &mut Tree<WorkspaceTab>,
    preset: LayoutPreset,
    width: f32,
    height: f32,
) {
    enforce_horizontal_bounds(tree, preset, width, false);
    enforce_vertical_bounds(tree, preset, height);
}

pub(crate) fn enforce_horizontal_bounds(
    tree: &mut Tree<WorkspaceTab>,
    preset: LayoutPreset,
    width: f32,
    compact: bool,
) {
    if width <= 0.0 {
        return;
    }
    let Some((parent, panes)) = top_split(tree) else {
        return;
    };
    let visible = panes.map(|pane| tree.is_visible(pane));
    let kids: Vec<_> = panes.into_iter().zip(visible).filter_map(|(p, v)| v.then_some(p)).collect();
    let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get(parent) else {
        return;
    };
    let mut allocated = linear.shares.split(&kids, width).into_iter();
    let mut widths = visible.map(|v| {
        if v {
            allocated.next().unwrap_or_default()
        } else {
            0.0
        }
    });
    if visible[0] {
        let left = preset_regions(preset).left;
        widths[0] = if compact {
            crate::app::panels::COMPACT_RAIL_WIDTH
        } else {
            widths[0].clamp(left.1, left.2)
        };
    }
    let usable = (width - widths[0]).max(1.0);
    if visible[1] {
        let min_editor = if compact { 260.0 } else { 310.0 };
        widths[1] = widths[1].clamp(min_editor, 740.0).min(usable * 0.73);
    }
    if visible[3] {
        let remaining = (usable - widths[1] - metrics::PREVIEW_MIN).max(120.0);
        widths[3] = widths[3].clamp(224.0, 390.0).min(remaining);
    }
    widths[2] = (usable - widths[1] - widths[3]).max(1.0);
    let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(parent) else {
        return;
    };
    for i in 0..4 {
        if visible[i] {
            linear.shares.set_share(panes[i], widths[i].max(1.0));
        }
    }
}

fn set_vertical_shares(tree: &mut Tree<WorkspaceTab>, height: f32, bottom: f32, clamp: bool) {
    let Some(root) = tree.root else {
        return;
    };
    let Some(timeline) = tree.tiles.find_pane(&WorkspaceTab::Timeline) else {
        return;
    };
    let Some(region) = direct_region(tree, root, timeline) else {
        return;
    };
    if !tree.is_visible(region) {
        return;
    }
    let Some(Tile::Container(Container::Linear(linear))) = tree.tiles.get_mut(root) else {
        return;
    };
    if linear.dir != LinearDir::Vertical || linear.children.len() != 2 {
        return;
    }
    let bottom = if clamp {
        let px = linear.shares.split(&linear.children, height);
        let Some(index) = linear.children.iter().position(|id| *id == region) else {
            return;
        };
        let min_bottom = if bottom.is_finite() {
            bottom.clamp(0.0, 420.0)
        } else {
            0.0
        };
        px[index].clamp(min_bottom, 420.0)
    } else {
        bottom
    }
    .min(height * 0.65);
    if let Some(top) = linear.children.iter().copied().find(|id| *id != region) {
        linear.shares.set_share(top, (height - bottom).max(1.0));
        linear.shares.set_share(region, bottom.max(1.0));
    }
}

/// Grow a sparse default to fit new lanes. Shrink an automatically fitted region
/// when lanes close, and preserve extra height a user gave the splitter.
/// Height currently occupied by the docked Timeline region within `height`, or
/// `0.0` when the Timeline pane is hidden or not in the root vertical split.
pub(crate) fn timeline_height(tree: &Tree<WorkspaceTab>, height: f32) -> f32 {
    if height <= 0.0 || !pane_visible(tree, WorkspaceTab::Timeline) {
        return 0.0;
    }
    let Some(root) = tree.root else { return 0.0 };
    let Some(pane) = tree.tiles.find_pane(&WorkspaceTab::Timeline) else {
        return 0.0;
    };
    let Some(region) = direct_region(tree, root, pane) else {
        return 0.0;
    };
    let Some(Container::Linear(linear)) = tree.tiles.get_container(root) else {
        return 0.0;
    };
    if linear.dir != LinearDir::Vertical {
        return 0.0;
    }
    let Some(index) = linear.children.iter().position(|id| *id == region) else {
        return 0.0;
    };
    linear.shares.split(&linear.children, height)[index].clamp(0.0, height)
}

pub(crate) fn fit_timeline_content(
    tree: &mut Tree<WorkspaceTab>,
    height: f32,
    previous: Option<f32>,
    desired: f32,
) {
    let Some(root) = tree.root else { return };
    let Some(pane) = tree.tiles.find_pane(&WorkspaceTab::Timeline) else {
        return;
    };
    let Some(region) = direct_region(tree, root, pane) else {
        return;
    };
    let Some(Container::Linear(linear)) = tree.tiles.get_container(root) else {
        return;
    };
    let Some(index) = linear.children.iter().position(|id| *id == region) else {
        return;
    };
    let current = linear.shares.split(&linear.children, height)[index];
    if desired > current || previous.is_some_and(|old| current <= old + 4.0) {
        set_vertical_shares(tree, height, desired, false);
    }
}

pub(crate) fn enforce_vertical_bounds(
    tree: &mut Tree<WorkspaceTab>,
    preset: LayoutPreset,
    height: f32,
) {
    if height > 0.0 {
        set_vertical_shares(tree, height, preset_regions(preset).bottom.1, true);
    }
}

fn direct_region(tree: &Tree<WorkspaceTab>, root: TileId, mut pane: TileId) -> Option<TileId> {
    loop {
        let parent = tree.tiles.parent_of(pane)?;
        if parent == root {
            return Some(pane);
        }
        pane = parent;
    }
}

pub(crate) fn set_detail_visible(tree: &mut Tree<WorkspaceTab>, visible: bool) -> bool {
    set_pane_visible(tree, WorkspaceTab::Inspector, visible)
}
pub(crate) fn detail_visible(tree: &Tree<WorkspaceTab>) -> bool {
    pane_visible(tree, WorkspaceTab::Inspector)
}

pub(crate) fn show_timeline(tree: &mut Tree<WorkspaceTab>) -> bool {
    show_pane(tree, WorkspaceTab::Timeline)
}
pub(crate) fn show_sidebar(tree: &mut Tree<WorkspaceTab>) -> bool {
    show_pane(tree, WorkspaceTab::Sidebar)
}
pub(crate) fn show_inspector(tree: &mut Tree<WorkspaceTab>) -> bool {
    show_pane(tree, WorkspaceTab::Inspector)
}

fn show_pane(tree: &mut Tree<WorkspaceTab>, tab: WorkspaceTab) -> bool {
    let Some(mut tile) = tree.tiles.find_pane(&tab) else {
        return false;
    };
    tree.set_visible(tile, true);
    while let Some(parent) = tree.tiles.parent_of(tile) {
        tile = parent;
        tree.set_visible(tile, true);
    }
    tree.make_active(|_id, tile| matches!(tile, Tile::Pane(pane) if *pane == tab));
    true
}

pub(crate) fn set_pane_visible(
    tree: &mut Tree<WorkspaceTab>,
    tab: WorkspaceTab,
    visible: bool,
) -> bool {
    let Some(tile) = tree.tiles.find_pane(&tab) else {
        return false;
    };
    tree.set_visible(tile, visible);
    true
}

pub(crate) fn persistence_path() -> PathBuf {
    animatix_core::paths::config_dir().join("workspace_layout.ron")
}

pub(crate) fn load_workspace_persistence(path: &Path) -> Option<WorkspacePersistence> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            tracing::warn!("Failed to read workspace layout {}: {err}", path.display());
            return None;
        },
    };
    let mut saved: WorkspacePersistence = match ron::from_str(&content) {
        Ok(saved) => saved,
        Err(err) => {
            tracing::warn!("Failed to parse workspace layout {}: {err}", path.display());
            return None;
        },
    };
    migrate_workspace(&mut saved);
    Some(saved)
}

/// Normalize a loaded workspace dock tree, resetting outdated layout versions to default.
pub(super) fn migrate_workspace(saved: &mut WorkspacePersistence) {
    let tree = &mut saved.tree;
    if saved.layout_version == WORKSPACE_LAYOUT_VERSION
        && top_split(tree).is_some()
        && tree.tiles.find_pane(&WorkspaceTab::Timeline).is_some()
    {
        close_optional_bottom_tab(tree, WorkspaceTab::Curves);
        close_optional_bottom_tab(tree, WorkspaceTab::Storyboard);
        return;
    }

    let preset = saved.layout_preset.unwrap_or(LayoutPreset::Animate);
    let [width, height] = saved
        .window_size
        .unwrap_or([INITIAL_WINDOW_SIZE.0 as f32, INITIAL_WINDOW_SIZE.1 as f32]);
    saved.tree = build_tree_for(preset, width, height);
    saved.layout_preset = Some(preset);
    saved.layout_version = WORKSPACE_LAYOUT_VERSION;
}

pub(crate) fn show_curve_comparison(tree: &mut Tree<WorkspaceTab>) {
    show_optional_bottom_tab(tree, WorkspaceTab::Curves);
}

pub(crate) fn toggle_curve_comparison(tree: &mut Tree<WorkspaceTab>) {
    toggle_optional_bottom_tab(tree, WorkspaceTab::Curves);
}

pub(crate) fn show_storyboard_comparison(tree: &mut Tree<WorkspaceTab>) {
    show_optional_bottom_tab(tree, WorkspaceTab::Storyboard);
}

pub(crate) fn toggle_storyboard_comparison(tree: &mut Tree<WorkspaceTab>) {
    toggle_optional_bottom_tab(tree, WorkspaceTab::Storyboard);
}

fn show_optional_bottom_tab(tree: &mut Tree<WorkspaceTab>, tab: WorkspaceTab) {
    if tree.tiles.find_pane(&tab).is_some() {
        show_pane(tree, tab);
        return;
    }
    let Some(timeline) = tree.tiles.find_pane(&WorkspaceTab::Timeline) else {
        return;
    };
    let pane = tree.tiles.insert_pane(tab);
    if let Some(parent) = tree.tiles.parent_of(timeline) {
        if let Some(Tile::Container(egui_tiles::Container::Tabs(tabs))) = tree.tiles.get_mut(parent)
        {
            tabs.add_child(pane);
            tabs.set_active(pane);
        } else {
            let group = tree.tiles.insert_tab_tile(vec![timeline, pane]);
            replace_region(tree, parent, timeline, group);
        }
    } else if tree.root == Some(timeline) {
        let group = tree.tiles.insert_tab_tile(vec![timeline, pane]);
        tree.root = Some(group);
    } else {
        tree.tiles.remove(pane);
        return;
    }
    show_pane(tree, tab);
}

fn toggle_optional_bottom_tab(tree: &mut Tree<WorkspaceTab>, tab: WorkspaceTab) {
    if close_optional_bottom_tab(tree, tab) {
        return;
    }
    show_optional_bottom_tab(tree, tab);
}

fn close_optional_bottom_tab(tree: &mut Tree<WorkspaceTab>, tab: WorkspaceTab) -> bool {
    let Some(pane) = tree.tiles.find_pane(&tab) else {
        return false;
    };
    let group_opt = tree.tiles.parent_of(pane);
    tree.remove_recursively(pane);
    if let Some(group) = group_opt
        && let Some(timeline) = tree.tiles.find_pane(&WorkspaceTab::Timeline)
        && tree.tiles.parent_of(timeline) == Some(group)
    {
        let should_unwrap = matches!(
            tree.tiles.get(group),
            Some(Tile::Container(egui_tiles::Container::Tabs(tabs)))
                if tabs.children.len() == 1 && tabs.children[0] == timeline
        );
        if should_unwrap && let Some(parent) = tree.tiles.parent_of(group) {
            replace_region(tree, parent, group, timeline);
            tree.tiles.remove(group);
        }
    }
    true
}

/// Carry the bottom-region height across temporary comparison tab changes.
fn replace_region(tree: &mut Tree<WorkspaceTab>, parent: TileId, from: TileId, to: TileId) {
    if let Some(Tile::Container(container)) = tree.tiles.get_mut(parent) {
        let _ = container.replace_child(from, to);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct SettingsPersistence {
    /// Display language preference, separate from authored source.
    #[serde(default)]
    pub interface_language: String,
    pub rebuild_debounce_ms: u64,
    pub scrub_step_s: f64,
    pub snap_fps: f32,
    pub undo_limit: usize,
    pub grid_size: f32,
    /// IDE appearance: "auto" | "light" | "dark". Defaults to "auto".
    #[serde(default = "default_app_theme")]
    pub app_theme: String,
    /// True when the user prefers reduced motion. Defaults to false.
    #[serde(default)]
    pub reduce_motion: bool,
    /// True when the local Live Studio MCP Bridge is enabled. Defaults to true.
    #[serde(default = "default_mcp_bridge_enabled")]
    pub mcp_bridge_enabled: bool,
    /// Density preference: "default" or "compact". Defaults to "default".
    #[serde(default = "default_density")]
    pub density: String,
    /// Optional directory containing eparts JSON theme files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_dir: Option<PathBuf>,
    /// Selected theme name inside `theme_dir`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_name: Option<String>,
    /// Persisted shortcut overrides keyed by stable binding name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, SavedShortcut>,
}

/// Load persisted shortcut overrides from the workspace persistence file.
pub(crate) fn default_density() -> String {
    "default".to_string()
}

pub(crate) fn default_app_theme() -> String {
    "auto".to_string()
}

pub(crate) fn default_mcp_bridge_enabled() -> bool {
    true
}

pub(crate) const WORKSPACE_LAYOUT_VERSION: u8 = 2;

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct WorkspacePersistence {
    pub(crate) tree: Tree<WorkspaceTab>,
    #[serde(default)]
    pub(crate) layout_version: u8,
    #[serde(default)]
    pub(crate) layout_preset: Option<LayoutPreset>,
    #[serde(default)]
    pub(crate) window_size: Option<[f32; 2]>,
    #[serde(default)]
    pub(crate) window_maximized: Option<bool>,
    #[serde(default)]
    pub(crate) settings: Option<SettingsPersistence>,
}

/// Persisted crash-recovery autosave preferences. Both fields are
/// `#[serde(default)]` so files written before autosave existed keep loading.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct AutosavePrefs {
    #[serde(default = "default_autosave_enabled")]
    pub enabled: bool,
    #[serde(default = "default_autosave_interval_s")]
    pub interval_s: f64,
}

impl Default for AutosavePrefs {
    fn default() -> Self {
        Self {
            enabled: default_autosave_enabled(),
            interval_s: default_autosave_interval_s(),
        }
    }
}

pub(crate) fn default_autosave_enabled() -> bool {
    true
}

pub(crate) fn default_autosave_interval_s() -> f64 {
    crate::app::stores::ui_store::DEFAULT_AUTOSAVE_INTERVAL_S
}
