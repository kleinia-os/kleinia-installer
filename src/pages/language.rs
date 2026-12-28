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

    /// The locales that can be offered, ordered like the languages they translate.
    ///
    /// Every locale of the system archive resolves to the language it would be shown in; only
    /// those with a released language are listed, and only the first locale of each, so a
    /// language never appears twice through two of its regions.
    fn list() -> Vec<Self> {
        let mut choices: Vec<(LanguageIdentifier, Self)> = vec![];
        for language in LANGUAGE_ROWS.iter() {
            let Some(released) = resolve_released(language.locale) else {
                continue;
            };
            if choices.iter().any(|(seen, _)| *seen == released) {
                continue;
            }
            choices.push((released, Self::new(language)));
        }
        choices.sort_by_key(|(released, _)| {
            crate::RELEASED_LANGS
                .iter()
                .position(|lang| lang == released)
                .unwrap_or(usize::MAX)
        });
        choices.into_iter().map(|(_, choice)| choice).collect()
    }
}

/// The released language a POSIX locale is shown in, or `None` when this build has no complete
/// translation for it.
///
/// A locale is matched by its language and by the script the locale solver settles that language
/// on, so `zh_CN` and `zh_SG` are shown as `zh-Hans` while `zh_TW` is not: it settles on
/// `zh-Hant`, which has no complete translation. The region is not part of the match, as a
/// language has a single translation in this build.
pub(crate) fn resolve_released(locale: &str) -> Option<LanguageIdentifier> {
    let locale = locale.parse::<LanguageIdentifier>().ok()?;
    if let Some(released) = crate::RELEASED_LANGS
        .iter()
        .find(|released| **released == locale)
    {
        return Some(released.clone());
    }
    // The script the solver settles the language on, once the locale itself is skipped: `zh_CN`
    // settles on `zh-Hans`, `zh_TW` on `zh-Hant`.
    let settled = crate::LOCALE_SOLVER
        .solve_locale(locale.clone())
        .into_iter()
        .filter(|solved| solved.language == locale.language)
        .find_map(|solved| solved.script);
    crate::RELEASED_LANGS
        .iter()
        .find(|released| {
            released.language == locale.language
                && match (&released.script, &settled) {
                    (Some(released_script), Some(settled)) => released_script == settled,
                    // only a language written in the same script can stand in for the locale
                    (Some(_), None) => false,
                    (None, _) => true,
                }
        })
        .cloned()
}

/// The direction text runs in for a language.
///
/// The languages written right to left are the ones whose own script is an RTL script; a language
/// whose script is written either way, such as Kurdish, is listed by the script the translation
/// uses here.
fn text_direction_for(lang: &LanguageIdentifier) -> gtk::TextDirection {
    const RIGHT_TO_LEFT: &[&str] = &[
        "ar", "arc", "ckb", "dv", "fa", "he", "iw", "ks", "ku", "ps", "sd", "ug", "ur", "yi",
    ];
    if RIGHT_TO_LEFT.contains(&lang.language.as_str()) {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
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
            .enumerate()
            .map(|(index, choice)| {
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
                // the row carries its own choice: looking the choice up by the row's position in
                // the list would follow the filtering and sorting of the list instead
                let sender = sender.clone();
                row.connect_activated(move |_| sender.input(LanguagePageMsg::Select(index)));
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
        model.show_selection();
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
                if self.choices.get(index).is_none() {
                    return;
                }
                self.selected = index;
                self.show_selection();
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
        if let Some(choice) = self.choices.get(index) {
            set_lang(choice.language);
        }
    }

    /// Show the tick on the selected row and take it off every other row.
    fn show_selection(&self) {
        for ((row, check), selected) in self.rows.iter().zip(ticks(&self.choices, self.selected)) {
            check.set_visible(selected);
            row.update_state(&[gtk::accessible::State::Selected(Some(selected))]);
        }
    }
}

/// Which rows carry the tick when the choice at `selected` is the one in use.
fn ticks(choices: &[Choice], selected: usize) -> Vec<bool> {
    (0..choices.len()).map(|index| index == selected).collect()
}

/// The choice for the locale the session runs in.
fn initial_choice(choices: &[Choice]) -> usize {
    let session_lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| resolve_released(value.split(['.', '@']).next().unwrap_or_default()));
    session_lang
        .and_then(|wanted| {
            choices.iter().position(|choice| {
                resolve_released(choice.language.locale).is_some_and(|released| released == wanted)
            })
        })
        .or_else(|| {
            choices
                .iter()
                .position(|choice| choice.language.locale == DEFAULT_LOCALE)
        })
        .unwrap_or_default()
}

/// Show the interface in the released language of `lang`, and remember its locale for the system
/// that is about to be installed.
fn set_lang(lang: &LanguageRow) {
    tracing::info!(lang.locale, "Using selected locale");
    let Some(released) = select_locale(lang) else {
        tracing::error!(
            lang.locale,
            "No complete translation for the selected locale"
        );
        return;
    };
    let loader = i18n_embed::fluent::fluent_language_loader!();
    let fallback = i18n_embed::LanguageLoader::fallback_language(&loader).clone();
    let mut locales = vec![released.clone()];
    if released != fallback {
        locales.push(fallback);
    }
    i18n_embed::LanguageLoader::load_languages(&loader, &crate::Localizations, &locales)
        .expect("fail to load languages");
    // a right-to-left language has to flip the layout as well as the text
    gtk::Widget::set_default_direction(text_direction_for(&released));
    *crate::LL.write() = loader;
}

/// Remember the locale of the chosen row for the installed system, and return the language the
/// interface is shown in. The locale, not the language, is what the installed system is told.
fn select_locale(lang: &LanguageRow) -> Option<LanguageIdentifier> {
    let released = resolve_released(lang.locale)?;
    APPLICATION_STATE.write().lang = Some(lang.locale.to_owned());
    Some(released)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(tag: &str) -> LanguageIdentifier {
        tag.parse().expect("valid language tag")
    }

    #[test]
    fn display_names_are_split() {
        assert_eq!(split_region("Deutsch (Schweiz)"), ("Deutsch", "Schweiz"));
        assert_eq!(split_region("中文（中国）"), ("中文", "中国"));
        assert_eq!(split_region("Esperanto"), ("Esperanto", ""));
        assert_eq!(capitalize("français"), "Français");
    }

    #[test]
    fn locales_resolve_to_their_released_language() {
        assert_eq!(resolve_released("zh_CN"), Some(lang("zh-Hans")));
        assert_eq!(resolve_released("en_US"), Some(lang("en-US")));
        // `zh-Hant` has no complete translation
        assert_eq!(resolve_released("zh_TW"), None);
        assert_eq!(resolve_released("de_DE"), None);
        assert_eq!(resolve_released("not-a-locale"), None);
    }

    #[test]
    fn released_languages_are_listed() {
        let choices = Choice::list();
        let listed = choices
            .iter()
            .map(|choice| resolve_released(choice.language.locale).expect("listed locales resolve"))
            .collect::<Vec<_>>();
        assert_eq!(listed, *crate::RELEASED_LANGS);
        assert_eq!(
            choices.first().map(|choice| choice.language.locale),
            Some("en_US")
        );
        assert!(
            choices
                .iter()
                .any(|choice| choice.language.locale == "zh_CN")
        );
    }

    #[test]
    fn untranslated_languages_are_not_listed() {
        let listed = |locale: &str| {
            Choice::list()
                .iter()
                .any(|choice| choice.language.locale == locale)
        };
        assert!(!listed("zh_TW"), "zh-Hant has no complete translation");
        assert!(!listed("en-owo"), "a joke translation is not released");
        assert!(!listed("ja_JP"));
    }

    #[test]
    fn right_to_left_languages_flip_the_layout() {
        assert_eq!(text_direction_for(&lang("en-US")), gtk::TextDirection::Ltr);
        assert_eq!(
            text_direction_for(&lang("zh-Hans")),
            gtk::TextDirection::Ltr
        );
        assert_eq!(text_direction_for(&lang("ar")), gtk::TextDirection::Rtl);
        assert_eq!(text_direction_for(&lang("he-IL")), gtk::TextDirection::Rtl);
    }

    fn choice_index(choices: &[Choice], locale: &str) -> usize {
        choices
            .iter()
            .position(|choice| choice.language.locale == locale)
            .expect("the language is listed")
    }

    fn ticked(ticks: &[bool]) -> Vec<usize> {
        ticks.iter().positions(|&ticked| ticked).collect::<Vec<_>>()
    }

    #[test]
    fn choosing_another_row_switches_the_language_and_moves_the_tick() {
        let choices = Choice::list();
        let english = choice_index(&choices, DEFAULT_LOCALE);
        let chinese = choice_index(&choices, "zh_CN");
        assert_ne!(english, chinese);

        // the session starts in English, so its row is the only one ticked
        assert_eq!(ticked(&ticks(&choices, english)), vec![english]);

        // choosing the other row applies its language and remembers its locale
        let released = select_locale(choices[chinese].language).expect("zh-CN is translated");
        assert_eq!(released, lang("zh-Hans"));
        assert_eq!(APPLICATION_STATE.read().lang.as_deref(), Some("zh_CN"));

        // the list is rebuilt from the same choices; the tick follows the selected row
        let rebuilt = Choice::list();
        assert_eq!(ticked(&ticks(&rebuilt, chinese)), vec![chinese]);
        assert_eq!(rebuilt[chinese].title, "简体中文");

        // and back again, so neither direction depends on the starting language
        let released = select_locale(choices[english].language).expect("en-US is translated");
        assert_eq!(released, lang("en-US"));
        assert_eq!(APPLICATION_STATE.read().lang.as_deref(), Some("en_US"));
        assert_eq!(ticked(&ticks(&rebuilt, english)), vec![english]);
    }
}
