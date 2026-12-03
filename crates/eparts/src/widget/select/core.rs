//! Constructors and builder setters for [`Select`].

use super::{FlatOption, Select};
use crate::widget::IntoWidgetId;

impl<'a> Select<'a> {
    /// Create a new flat `Select`.
    pub fn new<T: AsRef<str> + 'a>(
        id: impl IntoWidgetId,
        selected: &'a mut Option<usize>,
        options: &'a [T],
    ) -> Self {
        let flat_options = options
            .iter()
            .enumerate()
            .map(|(i, s)| FlatOption::Item {
                label: s.as_ref().to_string(),
                index: i,
            })
            .collect();

        Self::from_flat_options(id, selected, flat_options)
    }

    /// Create a new grouped `Select`.
    ///
    /// `groups` is a list of `(group_label, items)` slices. The selected
    /// index refers to the position of the item within the flattened
    /// sequence of all items (headers do not count).
    pub fn grouped(
        id: impl IntoWidgetId,
        selected: &'a mut Option<usize>,
        groups: &'a [(&'a str, &'a [&'a str])],
    ) -> Self {
        let mut flat_options = Vec::new();
        let mut global_index = 0usize;

        for (group_label, items) in groups {
            flat_options.push(FlatOption::Header(group_label.to_string()));
            for item in *items {
                flat_options.push(FlatOption::Item {
                    label: item.to_string(),
                    index: global_index,
                });
                global_index += 1;
            }
        }

        Self::from_flat_options(id, selected, flat_options)
    }

    fn from_flat_options(
        id: impl IntoWidgetId,
        selected: &'a mut Option<usize>,
        flat_options: Vec<FlatOption>,
    ) -> Self {
        Self {
            id: id.into_widget_id(),
            selected,
            flat_options,
            placeholder: "Select…",
            width: None,
            searchable: false,
            search_placeholder: "Search…",
            clearable: false,
            clear_label: "Clear",
            option_tooltip: None,
            on_select: None,
        }
    }

    /// Set the placeholder text shown when nothing is selected.
    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }

    /// Set a preferred trigger width in points, bounded by the available space.
    /// A justified layout such as `Ui::add_sized` still owns the trigger size.
    pub fn with_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Enable the search box inside the dropdown.
    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self
    }

    /// Set the search field placeholder. Use [`Self::searchable`] to show the field.
    pub fn search_placeholder(mut self, placeholder: &'a str) -> Self {
        self.search_placeholder = placeholder;
        self
    }

    /// Enable the clear ('x') button inside the dropdown.
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    /// Set the clear button tooltip and accessibility name.
    pub fn clear_label(mut self, label: &'a str) -> Self {
        self.clear_label = label;
        self
    }

    /// Provide a tooltip for each option, evaluated when that tooltip is shown.
    /// The index excludes group headings, like the selected index.
    pub fn with_option_tooltip(mut self, text: &'a dyn Fn(&egui::Ui, usize) -> String) -> Self {
        self.option_tooltip = Some(text);
        self
    }

    /// Handle an option activation by pointer or keyboard, including a pick of
    /// the already selected option. `Response::changed` reports value changes.
    pub fn on_select(mut self, action: &'a mut dyn FnMut(usize)) -> Self {
        self.on_select = Some(action);
        self
    }
}
