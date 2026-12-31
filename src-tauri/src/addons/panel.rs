//! Only the signed package can choose a layout. A tool supplies values, never
//! instructions, markup, actions or additional fields for the panel.
use super::*;

#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Panel {
    version: u8,
    pub title: String,
    columns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<String>,
    views: Vec<View>,
}

#[derive(Deserialize, Serialize, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum View {
    Cards {
        label: String,
        heading: String,
        fields: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
    },
    Totals {
        label: String,
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        measure: Option<String>,
    },
    Compare {
        label: String,
        heading: String,
        fields: Vec<String>,
    },
}

impl Panel {
    pub(super) fn valid(&self) -> bool {
        let label = |s: &str| usable(s, 80) && s.trim() == s && !s.chars().any(char::is_control);
        let mut columns = BTreeSet::new();
        let mut names = BTreeSet::new();
        let named = |name: &String| self.columns.contains(name);
        let fields = |items: &[String]| {
            let mut seen = BTreeSet::new();
            !items.is_empty() && items.iter().all(|f| named(f) && seen.insert(f))
        };
        self.version == 1
            && label(&self.title)
            && (1..=8).contains(&self.columns.len())
            && self
                .columns
                .iter()
                .all(|s| label(s) && columns.insert(s.to_lowercase()))
            && self.filter.as_ref().is_none_or(named)
            && (1..=6).contains(&self.views.len())
            && self.views.iter().all(|view| {
                let (name, valid) = match view {
                    View::Cards {
                        label,
                        heading,
                        fields: items,
                        group,
                    } => (
                        label,
                        named(heading) && fields(items) && group.as_ref().is_none_or(named),
                    ),
                    View::Compare {
                        label,
                        heading,
                        fields: items,
                    } => (label, named(heading) && fields(items)),
                    View::Totals {
                        label,
                        group,
                        measure,
                    } => (label, named(group) && measure.as_ref().is_none_or(named)),
                };
                valid && label(name) && names.insert(name.to_lowercase())
            })
    }

    pub(super) fn accepts(&self, table: &Value) -> bool {
        // display_table already requires short rectangular rows of safe cells.
        table["columns"] == json!(self.columns)
            && self.views.iter().all(|view| {
                let View::Totals {
                    measure: Some(field),
                    ..
                } = view
                else {
                    return true;
                };
                self.columns
                    .iter()
                    .position(|column| column == field)
                    .is_some_and(|index| {
                        table["rows"]
                            .as_array()
                            .is_some_and(|rows| rows.iter().all(|row| row[index].is_i64()))
                    })
            })
    }
}
