use crate::cfg::InstallationType;
use libreadymade::disks::Disk;
use relm4::SharedState;

/// What the user has chosen so far.
#[derive(Default, Clone, educe::Educe)]
#[educe(Debug)]
pub struct ApplicationState {
    pub destination_disk: Option<Disk>,
    pub encrypt: bool,
    #[educe(Debug(ignore))]
    pub encryption_key: Option<String>,
    pub tpm: bool,
    pub lang: Option<String>,
    pub hostname: Option<String>,
    pub installation_type: Option<InstallationType>,
}

impl ApplicationState {
    /// The model of the selected disk, without the kernel name that is appended to it.
    pub fn disk_model(&self) -> String {
        self.destination_disk
            .as_ref()
            .map(|disk| disk_model(disk).to_owned())
            .unwrap_or_default()
    }
}

/// `disk_name` reads `model (kernel name)`, or just the kernel name if there is no model.
pub fn disk_model(disk: &Disk) -> &str {
    disk.disk_name
        .strip_suffix(&format!(" ({})", kernel_name(disk)))
        .unwrap_or(&disk.disk_name)
}

pub fn kernel_name(disk: &Disk) -> String {
    disk.devpath
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub static APPLICATION_STATE: SharedState<ApplicationState> = SharedState::new();

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(name: &str) -> Disk {
        Disk {
            disk_name: name.to_owned(),
            os_name: None,
            devpath: "/dev/sda".into(),
            size: bytesize::ByteSize::b(0),
        }
    }

    #[test]
    fn the_kernel_name_is_not_part_of_the_model() {
        assert_eq!(disk_model(&disk("WD Blue (sda)")), "WD Blue");
        assert_eq!(disk_model(&disk("Disk (old) (sda)")), "Disk (old)");
        assert_eq!(disk_model(&disk("sda")), "sda");
    }
}
