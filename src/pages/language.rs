use crate::{
    brand::{BrandMark, Crop},
    prelude::*,
    step::when_shown,
};
use i18n_embed::unic_langid::LanguageIdentifier;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Debug)]
struct LanguageRow {
    locale: &'static str,
    name: &'static str,
    native_name: &'static str,
}

taidan_proc_macros::comptime_localedef_langrows!(LANGUAGE_ROWS);

const DEFAULT_LOCALE: &str = "en_US";

/// Shown first, in this order: the main locales of the languages the installer is translated to.
const FEATURED_LOCALES: &[&str] = &[
    "zh_CN", "en_US", "zh_TW", "ja_JP", "ko_KR", "de_DE", "fr_FR", "es_ES", "it_IT", "pt_BR",
    "ru_RU", "nl_NL", "pl_PL", "sv_SE", "fi_FI", "cs_CZ", "tr_TR", "vi_VN", "id_ID", "th_TH",
    "ar_EG", "oc_FR", "yue_HK",
];

/// A language as it is listed: both parts are written in the language itself.
struct Choice {
    language: &'static LanguageRow,
    title: String,
    region: String,
    /// Lowercase text the search looks through.
    keywords: String,
}

impl Choice {
    fn new(language: &'static LanguageRow) -> Self {
        let (title, region) = split_region(language.native_name);
        let title = match language.locale {
            "zh_CN" | "zh_SG" => "简体中文".to_owned(),
            "zh_TW" | "zh_HK" => "繁體中文".to_owned(),
            _ => capitalize(title),
        };
        let keywords = format!(
            "{title} {} {} {}",
            language.native_name, language.name, language.locale
        )
        .to_lowercase();
        Self {
            language,
            title,
            region: region.to_owned(),
            keywords,
        }
    }

    fn list() -> Vec<Self> {
        let rank = |language: &LanguageRow| {
            FEATURED_LOCALES
                .iter()
                .position(|locale| *locale == language.locale)
                .unwrap_or(FEATURED_LOCALES.len())
        };
        LANGUAGE_ROWS
            .iter()
            // a joke translation this build does not have
            .filter(|language| language.locale != "en-owo")
            .sorted_by_key(|language| rank(language))
            .map(Self::new)
            .collect()
    }
}

/// Split a display name such as `Deutsch (Schweiz)` or `中文（中国）`.
fn split_region(name: &str) -> (&str, &str) {
    name.split_once(['(', '（'])
        .map_or((name, ""), |(language, region)| {
            (language.trim(), region.trim_end_matches([')', '）']).trim())
        })
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub struct LanguagePage {
    choices: Rc<Vec<Choice>>,
    /// The row of each choice and its check mark.
    rows: Vec<(adw::ActionRow, gtk::Image)>,
    list: gtk::ListBox,
    query: Rc<RefCell<String>>,
    selected: usize,
}

#[derive(Debug)]
pub enum LanguagePageMsg {
    Update,
    Search(String),
    Select(usize),
    /// Enter was pressed in the search field.
    Confirm,
}

#[relm4::component(pub)]
impl SimpleComponent for LanguagePage {
    type Init = ();
    type Input = LanguagePageMsg;
    type Output = AppMsg;

    view! {
        #[name = "page"]
        adw::NavigationPage {
            set_tag: Some(Page::Language.tag()),
            #[watch]
            set_title: &t!("page-language"),

            #[wrap(Some)]
            set_child = &gtk::Grid {
                set_column_homogeneous: true,
                set_row_homogeneous: true,

                attach[0, 0, 8, 1] = &gtk::WindowHandle {
                    set_vexpand: true,
                    add_css_class: "brand",

                    gtk::Overlay {
                        #[wrap(Some)]
                        set_child = &BrandMark {
                            set_crop: Crop::Panel,
                        },
                        add_overlay = &gtk::Label {
                            add_css_class: "brand-greeting",
                            set_accessible_role: gtk::AccessibleRole::Heading,
                            #[watch]
                            set_label: &t!("page-language-greeting"),
                            set_halign: gtk::Align::Start,
                            set_valign: gtk::Align::End,
                            set_xalign: 0.0,
                            set_wrap: true,
                            set_wrap_mode: gtk::pango::WrapMode::WordChar,
                            set_margin_horizontal: 36,
                            set_margin_bottom: 36,
                        },
                    },
                },

                attach[8, 0, 11, 1] = &adw::ToolbarView {
                    add_top_bar = &adw::HeaderBar {
                        set_show_title: false,
                    },
                    #[name = "search"]
                    add_top_bar = &gtk::SearchEntry {
                        #[watch]
                        set_placeholder_text: Some(&t!("page-language-search-lang")),
                        set_margin_horizontal: 24,
                        set_margin_bottom: 12,
                        connect_search_changed[sender] => move |entry| {
                            sender.input(LanguagePageMsg::Search(entry.text().to_lowercase()));
                        },
                        connect_activate => LanguagePageMsg::Confirm,
                    },

                    #[wrap(Some)]
                    set_content = &gtk::ScrolledWindow {
                        set_hscrollbar_policy: gtk::PolicyType::Never,

                        #[local_ref]
                        list -> gtk::ListBox {
                            add_css_class: "boxed-list",
                            set_selection_mode: gtk::SelectionMode::None,
                            set_valign: gtk::Align::Start,
                            set_margin_top: 2,
                            set_margin_bottom: 12,
                            set_margin_horizontal: 24,
                            connect_row_activated[sender] => move |_, row| {
                                if let Ok(index) = usize::try_from(row.index()) {
                                    sender.input(LanguagePageMsg::Select(index));
                                }
                            },
                            #[wrap(Some)]
                            set_placeholder = &gtk::Label {
                                add_css_class: "dimmed",
                                #[watch]
                                set_label: &t!("page-language-none"),
                                set_margin_vertical: 24,
                            },
                        },
                    },

                    add_bottom_bar = &gtk::Box {
                        set_halign: gtk::Align::Center,
                        set_margin_top: 12,
                        set_margin_bottom: 24,

                        #[name = "next"]
                        gtk::Button {
                            add_css_class: "pill",
                            add_css_class: "suggested-action",
                            #[watch]
                            set_label: &t!("next"),
                            connect_clicked[sender] => move |_| {
                                sender.output(AppMsg::GoTo(Page::Welcome)).unwrap();
                            },
                        },
                    },
                },
            },
        }
    }

    fn init(
        (): Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let choices = Rc::new(Choice::list());
        let list = gtk::ListBox::new();
        let rows = choices
            .iter()
            .map(|choice| {
                let check = gtk::Image::builder()
                    .icon_name("object-select-symbolic")
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .visible(false)
                    .build();
                let row = adw::ActionRow::builder()
                    .title(gtk::glib::markup_escape_text(&choice.title))
                    .subtitle(gtk::glib::markup_escape_text(&choice.region))
                    .activatable(true)
                    .build();
                row.add_suffix(&check);
                list.append(&row);
                (row, check)
            })
            .collect_vec();

        let query = Rc::new(RefCell::new(String::new()));
        let (filter_choices, filter_query) = (Rc::clone(&choices), Rc::clone(&query));
        list.set_filter_func(move |row| {
            usize::try_from(row.index())
                .ok()
                .and_then(|index| filter_choices.get(index))
                .is_some_and(|choice| choice.keywords.contains(&*filter_query.borrow()))
        });

        let selected = initial_choice(&choices);
        let model = Self {
            choices,
            rows,
            list: list.clone(),
            query,
            selected,
        };
        let list = &list;
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.next), &widgets.search);

        // typing anywhere on the page searches
        widgets.search.set_key_capture_widget(Some(&widgets.page));
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| LanguagePageMsg::Update);
        model.select(selected);

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            LanguagePageMsg::Update => {}
            LanguagePageMsg::Search(query) => {
                self.query.replace(query);
                self.list.invalidate_filter();
            }
            LanguagePageMsg::Select(index) => {
                self.mark(self.selected, false);
                self.selected = index;
                self.select(index);
            }
            LanguagePageMsg::Confirm => {
                let query = self.query.borrow();
                let matches = |choice: &Choice| choice.keywords.contains(&*query);
                if self.choices.get(self.selected).is_some_and(matches) {
                    sender.output(AppMsg::GoTo(Page::Welcome)).unwrap();
                } else if let Some(index) = self.choices.iter().position(matches) {
                    sender.input(LanguagePageMsg::Select(index));
                }
            }
        }
    }
}

impl LanguagePage {
    fn select(&self, index: usize) {
        self.mark(index, true);
        if let Some(choice) = self.choices.get(index) {
            set_lang(choice.language);
        }
    }

    fn mark(&self, index: usize, selected: bool) {
        if let Some((row, check)) = self.rows.get(index) {
            check.set_visible(selected);
            row.update_state(&[gtk::accessible::State::Selected(Some(selected))]);
        }
    }
}

/// The choice for the locale the session runs in.
fn initial_choice(choices: &[Choice]) -> usize {
    let position = |locale: &str| {
        choices
            .iter()
            .position(|choice| choice.language.locale == locale)
    };
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| position(value.split(['.', '@']).next().unwrap_or_default()))
        .or_else(|| position(DEFAULT_LOCALE))
        .unwrap_or_default()
}

fn set_lang(lang: &LanguageRow) {
    tracing::info!(lang.locale, "Using selected locale");
    let Ok(locale) = lang
        .locale
        .parse::<LanguageIdentifier>()
        .inspect_err(|e| tracing::error!(?e, "Cannot apply language"))
    else {
        return;
    };
    let mut locales = crate::LOCALE_SOLVER
        .solve_locale(locale)
        .into_iter()
        .filter(|li| crate::AVAILABLE_LANGS.contains(li))
        .collect_vec();
    let loader = i18n_embed::fluent::fluent_language_loader!();
    if locales.is_empty() {
        locales.push(i18n_embed::LanguageLoader::fallback_language(&loader).clone());
    }
    i18n_embed::LanguageLoader::load_languages(&loader, &crate::Localizations, &locales)
        .expect("fail to load languages");
    *crate::LL.write() = loader;
    APPLICATION_STATE.write().lang = Some(lang.locale.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_are_split() {
        assert_eq!(split_region("Deutsch (Schweiz)"), ("Deutsch", "Schweiz"));
        assert_eq!(split_region("中文（中国）"), ("中文", "中国"));
        assert_eq!(split_region("Esperanto"), ("Esperanto", ""));
        assert_eq!(capitalize("français"), "Français");
    }

    #[test]
    fn featured_locales_exist_and_come_first() {
        let choices = Choice::list();
        for (locale, choice) in FEATURED_LOCALES.iter().zip(&choices) {
            assert_eq!(*locale, choice.language.locale);
        }
    }
}
