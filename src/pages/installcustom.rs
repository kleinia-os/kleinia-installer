use crate::{
    prelude::*,
    step::{StepView, when_shown},
    system::{self, Partition},
};
use gtk::{gio, glib};
use libreadymade::prelude::{Mount, Mounts};
use std::path::PathBuf;

/// How one existing partition is used by the new system.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MountTarget {
    partition: String,
    mountpoint: String,
    options: String,
}

impl MountTarget {
    fn to_mount(&self) -> Mount {
        Mount::new(
            PathBuf::from(&self.partition),
            PathBuf::from(&self.mountpoint),
            self.options.clone(),
            None,
            None,
            None,
        )
    }

    fn is_valid(&self) -> bool {
        !self.partition.is_empty() && self.mountpoint.starts_with('/')
    }
}

const ROOT: &str = "/";
/// The mount points offered in the dialog. Any other one can be typed in.
const KNOWN_MOUNTPOINTS: [&str; 5] = [ROOT, "/boot", "/boot/efi", "/home", "/var"];

fn mountpoint_names() -> Vec<String> {
    vec![
        t!("parttype-root", path = "/"),
        t!("parttype-extendedboot", path = "/boot"),
        t!("parttype-esp", path = "/boot/efi"),
        t!("parttype-home", path = "/home"),
        t!("parttype-var", path = "/var"),
        t!("parttype-other"),
    ]
}

pub struct InstallCustomPage {
    targets: Vec<MountTarget>,
    list: gtk::ListBox,
}

#[derive(Debug)]
pub enum InstallCustomPageMsg {
    Update,
    /// Open the dialog for the target at this index, or for a new one.
    Edit(Option<usize>),
    Save(Option<usize>, MountTarget),
    Remove(usize),
    OpenTool,
}

#[derive(Debug)]
pub enum InstallCustomPageCmd {
    Partitions(Option<usize>, Result<Vec<Partition>>),
}

#[relm4::component(pub)]
impl Component for InstallCustomPage {
    type Init = ();
    type Input = InstallCustomPageMsg;
    type Output = AppMsg;
    type CommandOutput = InstallCustomPageCmd;

    view! {
        adw::NavigationPage {
            set_tag: Some(Page::InstallCustom.tag()),
            #[watch]
            set_title: &t!("page-installcustom"),

            #[wrap(Some)]
            #[template]
            set_child = &StepView {
                #[template_child]
                title {
                    #[watch]
                    set_label: &t!("page-installcustom-title"),
                },
                #[template_child]
                subtitle {
                    #[watch]
                    set_label: &t!("page-installcustom-subtitle"),
                },
                #[template_child]
                content {
                    #[local_ref]
                    list -> gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,
                    },
                    gtk::ListBox {
                        add_css_class: "boxed-list",
                        set_selection_mode: gtk::SelectionMode::None,

                        adw::ButtonRow {
                            set_start_icon_name: Some("drive-harddisk-symbolic"),
                            #[watch]
                            set_title: &t!("page-installcustom-tool"),
                            connect_activated => InstallCustomPageMsg::OpenTool,
                        },
                    },
                    gtk::Label {
                        add_css_class: "dimmed",
                        set_justify: gtk::Justification::Center,
                        set_wrap: true,
                        #[watch]
                        set_visible: !model.has_root(),
                        #[watch]
                        set_label: &t!("page-installcustom-need-root"),
                    },
                },
                #[template_child]
                actions {
                    #[name = "next"]
                    gtk::Button {
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        #[watch]
                        set_sensitive: model.has_root(),
                        #[watch]
                        set_label: &t!("next"),
                        connect_clicked[sender] => move |_| {
                            sender.output(AppMsg::GoTo(Page::Confirmation)).unwrap();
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
        let model = Self {
            targets: vec![],
            list: gtk::ListBox::new(),
        };
        model.show_targets(&sender);
        let list = &model.list;
        let widgets = view_output!();
        when_shown(&root, Some(&widgets.next), list);
        APPLICATION_STATE.subscribe(sender.input_sender(), |_| InstallCustomPageMsg::Update);
        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>, root: &Self::Root) {
        match message {
            InstallCustomPageMsg::Update => self.show_targets(&sender),
            InstallCustomPageMsg::Edit(index) => {
                // read them every time, they may have been changed with a partitioning tool
                sender.spawn_oneshot_command(move || {
                    InstallCustomPageCmd::Partitions(index, system::list_partitions())
                });
            }
            InstallCustomPageMsg::Save(index, target) => {
                match index.and_then(|index| self.targets.get_mut(index)) {
                    Some(existing) => *existing = target,
                    None => self.targets.push(target),
                }
                self.show_targets(&sender);
            }
            InstallCustomPageMsg::Remove(index) => {
                if index < self.targets.len() {
                    self.targets.remove(index);
                }
                self.show_targets(&sender);
            }
            InstallCustomPageMsg::OpenTool => match &system::partition_tools()[..] {
                [] => sender
                    .output(AppMsg::Toast(t!("page-installcustom-tool-none")))
                    .unwrap(),
                [tool] => launch_tool(tool, root, &sender),
                tools => choose_tool(tools, root, &sender),
            },
        }
    }

    fn update_cmd(
        &mut self,
        message: Self::CommandOutput,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        let InstallCustomPageCmd::Partitions(index, partitions) = message;
        let toast = match partitions {
            Ok(partitions) if !partitions.is_empty() => {
                let target = index.and_then(|index| self.targets.get(index)).cloned();
                edit_target(target, &partitions, root, {
                    let sender = sender.clone();
                    move |target| sender.input(InstallCustomPageMsg::Save(index, target))
                });
                return;
            }
            Ok(_) => t!("dialog-mp-no-parts"),
            Err(err) => format!("{}: {err}", t!("dialog-mp-parts-failed")),
        };
        sender.output(AppMsg::Toast(toast)).unwrap();
    }
}

impl InstallCustomPage {
    pub fn mounts(&self) -> Mounts {
        Mounts(self.targets.iter().map(MountTarget::to_mount).collect())
    }

    fn has_root(&self) -> bool {
        self.targets.iter().any(|target| target.mountpoint == ROOT)
    }

    fn show_targets(&self, sender: &ComponentSender<Self>) {
        self.list.remove_all();
        for (index, target) in self.targets.iter().enumerate() {
            let subtitle = [&*target.partition, &*target.options]
                .into_iter()
                .filter(|part| !part.is_empty())
                .join(" · ");
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&target.mountpoint))
                .subtitle(glib::markup_escape_text(&subtitle))
                .build();
            for (icon, label, message) in [
                (
                    "document-edit-symbolic",
                    t!("installtype-edit-mp"),
                    (|index| InstallCustomPageMsg::Edit(Some(index))) as fn(usize) -> _,
                ),
                (
                    "user-trash-symbolic",
                    t!("installtype-rm-mp"),
                    InstallCustomPageMsg::Remove,
                ),
            ] {
                let button = gtk::Button::builder()
                    .icon_name(icon)
                    .tooltip_text(label)
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                let sender = sender.clone();
                button.connect_clicked(move |_| sender.input(message(index)));
                row.add_suffix(&button);
            }
            self.list.append(&row);
        }

        let add = adw::ButtonRow::builder()
            .title(t!("page-installcustom-add"))
            .start_icon_name("list-add-symbolic")
            .build();
        let sender = sender.clone();
        add.connect_activated(move |_| sender.input(InstallCustomPageMsg::Edit(None)));
        self.list.append(&add);
    }
}

/// Ask for a partition and how to use it. `save` gets the answer unless the dialog is dismissed.
fn edit_target(
    target: Option<MountTarget>,
    partitions: &[Partition],
    page: &adw::NavigationPage,
    save: impl Fn(MountTarget) + 'static,
) {
    let target = target.unwrap_or_else(|| MountTarget {
        mountpoint: ROOT.to_owned(),
        ..MountTarget::default()
    });
    let paths = partitions
        .iter()
        .map(|partition| partition.path.clone())
        .collect_vec();
    let labels = partitions
        .iter()
        .map(|partition| format!("{} · {}", partition.path, glib::format_size(partition.size)))
        .collect_vec();
    let names = mountpoint_names();
    let other = KNOWN_MOUNTPOINTS.len();

    let partition = combo_row(&t!("dialog-mp-part"), &labels);
    select(
        &partition,
        (paths.iter())
            .position(|path| *path == target.partition)
            .unwrap_or_default(),
    );
    let usage = combo_row(&t!("dialog-mp-at"), &names);
    let known = (KNOWN_MOUNTPOINTS.iter()).position(|path| *path == target.mountpoint);
    select(&usage, known.unwrap_or(other));
    let path = adw::EntryRow::builder()
        .title(t!("dialog-mp-path"))
        .text(&target.mountpoint)
        .visible(known.is_none())
        .activates_default(true)
        .build();
    let options = adw::EntryRow::builder()
        .title(t!("dialog-mp-opts"))
        .text(&target.options)
        .activates_default(true)
        .build();
    let group = adw::PreferencesGroup::new();
    group.add(&partition);
    group.add(&usage);
    group.add(&path);
    group.add(&options);

    let button = gtk::Button::builder()
        .label(t!("dialog-mp-save"))
        .css_classes(["suggested-action"])
        .build();
    let header = adw::HeaderBar::new();
    header.pack_end(&button);
    let content = adw::Clamp::builder()
        .child(&group)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title(t!("dialog-mp-title"))
        .content_width(480)
        .child(&view)
        .default_widget(&button)
        .build();

    let answer = {
        let (partition, usage, path, options) = (
            partition.downgrade(),
            usage.downgrade(),
            path.downgrade(),
            options.downgrade(),
        );
        move || {
            let usage = usage.upgrade()?.selected() as usize;
            Some(MountTarget {
                partition: paths
                    .get(partition.upgrade()?.selected() as usize)
                    .cloned()
                    .unwrap_or_default(),
                mountpoint: KNOWN_MOUNTPOINTS.get(usage).map_or_else(
                    || path.upgrade().map(|path| path.text().trim().to_owned()),
                    |path| Some((*path).to_owned()),
                )?,
                options: options.upgrade()?.text().trim().to_owned(),
            })
        }
    };
    let answer = std::rc::Rc::new(answer);

    let validate = {
        let (answer, button, path) = (answer.clone(), button.downgrade(), path.downgrade());
        move |usage: usize| {
            if let Some(path) = path.upgrade() {
                path.set_visible(usage == other);
            }
            if let Some(button) = button.upgrade() {
                button.set_sensitive(answer().is_some_and(|target| target.is_valid()));
            }
        }
    };
    let on_type = validate.clone();
    path.connect_changed(move |_| on_type(other));
    usage.connect_selected_notify(move |usage| validate(usage.selected() as usize));

    let closing = dialog.downgrade();
    button.connect_clicked(move |_| {
        if let Some(target) = answer() {
            save(target);
        }
        if let Some(dialog) = closing.upgrade() {
            dialog.close();
        }
    });
    dialog.present(Some(page));
}

fn combo_row(title: &str, items: &[String]) -> adw::ComboRow {
    let items = items.iter().map(String::as_str).collect_vec();
    adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&items))
        .build()
}

fn select(row: &adw::ComboRow, index: usize) {
    row.set_selected(u32::try_from(index).unwrap_or(gtk::INVALID_LIST_POSITION));
}

fn launch_tool(
    tool: &gio::DesktopAppInfo,
    widget: &impl IsA<gtk::Widget>,
    sender: &ComponentSender<InstallCustomPage>,
) {
    let context = widget.display().app_launch_context();
    if let Err(err) = tool.launch(&[], Some(&context)) {
        let name = tool.display_name().to_string();
        let toast = t!("page-installcustom-tool-failed", tool = name);
        sender
            .output(AppMsg::Toast(format!("{toast}: {err}")))
            .unwrap();
    }
}

fn choose_tool(
    tools: &[gio::DesktopAppInfo],
    page: &adw::NavigationPage,
    sender: &ComponentSender<InstallCustomPage>,
) {
    let group = adw::PreferencesGroup::new();
    let content = adw::Clamp::builder()
        .child(&group)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title(t!("page-installcustom-tool-title"))
        .content_width(380)
        .child(&view)
        .build();
    for tool in tools {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&tool.display_name()))
            .activatable(true)
            .build();
        if let Some(icon) = tool.icon() {
            let image = gtk::Image::from_gicon(&icon);
            image.set_icon_size(gtk::IconSize::Large);
            row.add_prefix(&image);
        }
        let (tool, sender, dialog) = (tool.clone(), sender.clone(), dialog.downgrade());
        row.connect_activated(move |row| {
            launch_tool(&tool, row, &sender);
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
        });
        group.add(&row);
    }
    dialog.present(Some(page));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_need_a_partition_and_an_absolute_mountpoint() {
        let target = |partition: &str, mountpoint: &str| MountTarget {
            partition: partition.to_owned(),
            mountpoint: mountpoint.to_owned(),
            options: String::new(),
        };
        assert!(target("/dev/sda1", "/srv").is_valid());
        assert!(!target("", "/").is_valid());
        assert!(!target("/dev/sda1", "srv").is_valid());
        assert!(!target("/dev/sda1", "").is_valid());
    }
}
