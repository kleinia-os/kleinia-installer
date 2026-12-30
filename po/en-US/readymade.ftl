next = Continue

# Window
window-title = Install { $distro }
quit-title = Quit the installer?
quit-body = Nothing on your disks has been erased. You can open the installer again from the Kleinia folder in the app grid.
quit-stay = Keep Installing
quit-leave = Quit Installer
quit-busy-title = The installer can’t quit now
quit-busy-body = The system is being written to the disk. If it is interrupted, this computer may not start.
quit-busy-ok = Got It

# Language
page-language = Language
page-language-greeting = Welcome
page-language-search-lang = Search languages
page-language-none = No matching language

# Welcome
page-welcome = Welcome
page-welcome-desc = Install it on this computer, or try it first. Trying it changes nothing on your disks.
page-welcome-try = Try It First
page-welcome-install = Install { $distro }

# Disk
page-destination = Disk
page-destination-title = Where should it be installed?
page-destination-subtitle = Everything on the selected disk will be erased
page-destination-subtitle-custom = Choose the disk that holds the partitions you want to use
page-destination-scanning = Looking for disks…
page-destination-no-disk = No disks found
page-destination-no-disk-desc = Check that the disk is connected. Some computers need the storage mode set to AHCI in the firmware settings first.
page-destination-scan-failed = Couldn’t look for disks
page-destination-rescan = Search Again
disk-has-os = Existing system: { $os }
disk-no-os = No other system found
disk-mounted-at = In use, mounted at { $mountpoint }
disk-open = In use by another app

# A disk that cannot be installed to right now
problem-title = { $disk } is in use
problem-mounted = Unmount it to continue. Its files are not affected.
problem-mounted-at = It is mounted at { $mountpoint }. Unmount it to continue. Its files are not affected.
problem-open = Close these apps to continue: { $processes }
problem-check-failed = Couldn’t check whether { $disk } is in use
problem-unmount = Unmount
problem-unmounted = Unmounted { $disk }
problem-unmount-failed = Couldn’t unmount { $disk }

# Installation type
page-installationtype = Installation Type
page-installationtype-title = How should it be installed?
page-installationtype-entire = Use the entire disk
page-installationtype-entire-desc = Erase the disk and set everything up automatically
page-installationtype-chromebook = Chromebook
page-installationtype-chromebook-desc = Erase the disk and add the boot loader Chromebooks need
page-installationtype-custom = Custom partitions
page-installationtype-custom-desc = Choose which existing partitions to use
page-installationtype-dual = Install alongside another system
page-installationtype-dual-desc = Not available yet

# Custom partitions
page-installcustom = Custom Partitions
page-installcustom-title = Which partitions should be used?
page-installcustom-subtitle = The partitions are used as they are and will not be formatted
page-installcustom-tool = Open Partitioning Tool…
page-installcustom-tool-title = Partitioning Tools
page-installcustom-tool-none = No partitioning tool is installed
page-installcustom-tool-failed = Couldn’t open { $tool }
page-installcustom-add = Add Partition…
page-installcustom-need-root = Add a partition mounted at / to continue
installtype-edit-mp = Edit
installtype-rm-mp = Remove
dialog-mp-title = Partition
dialog-mp-part = Partition
dialog-mp-at = Use as
dialog-mp-path = Mount point
dialog-mp-opts = Mount options
dialog-mp-save = Save
dialog-mp-no-parts = No partitions found
dialog-mp-parts-failed = Couldn’t read the partitions
parttype-root = System ({ $path })
parttype-extendedboot = Boot loader ({ $path })
parttype-esp = EFI system partition ({ $path })
parttype-home = Personal files ({ $path })
parttype-var = Variable data ({ $path })
parttype-other = Other mount point

# Encryption
page-encryption = Encryption
page-encryption-title = Encrypt the disk?
page-encryption-subtitle = If the computer is lost, nobody else can read what is on it
page-encryption-switch = Encrypt disk
page-encryption-switch-desc = It has to be unlocked every time the computer starts
page-encryption-tpm = Unlock automatically on this computer
page-encryption-tpm-desc = Uses the TPM security chip, so the password is rarely needed
page-encryption-password = Encryption password
page-encryption-repeat = Enter it again
page-encryption-strength = Password strength
page-encryption-hint-empty = At least 8 characters
page-encryption-hint-short = { $missing ->
    [one] 1 more character needed
   *[other] { $missing } more characters needed
}
page-encryption-hint-mismatch = The passwords don’t match
page-encryption-hint-repeat = Enter the same password again
page-encryption-hint-fair = Good enough. A longer one is safer
page-encryption-hint-strong = Strong password
page-encryption-warning = Keep the password safe. If you forget it, nobody can recover the disk.

# Host name
page-hostname = Host name
page-hostname-title = Name this computer
page-hostname-subtitle = Other devices on the network see this name. Leave it empty to use the default.
page-hostname-entry = Computer name
page-hostname-hint-invalid = Use 1 to 63 letters, digits or hyphens, and start and end with a letter or digit.

# Confirmation
page-confirmation = Confirm
page-confirmation-title = Erase { $disk } and install?
page-confirmation-title-custom = Install to the selected partitions?
page-confirmation-os-title = { $os } and its files will be permanently deleted
page-confirmation-os-body = This can’t be undone. Make sure important files are backed up to another disk.
page-confirmation-erase-note = Everything on the disk will be permanently deleted. This can’t be undone.
page-confirmation-custom-note = Existing files on these partitions may be overwritten. This can’t be undone.
page-confirmation-system = System
page-confirmation-disk = Disk
page-confirmation-type = Installation type
page-confirmation-hostname = Computer name
page-confirmation-hostname-default = Default
page-confirmation-partitions = Partitions
page-confirmation-encryption = Disk encryption
page-confirmation-encryption-off = Off
page-confirmation-encryption-tpm = On, unlocks automatically
page-confirmation-encryption-password = On, password at startup
page-confirmation-erase = Erase and Install
page-confirmation-install = Install

dialog-confirm-warn-efipartfound-title = The EFI partition on this disk will be erased
dialog-confirm-warn-efipartfound-desc = { $disk } has an EFI partition. Erasing the disk wipes it along with everything else and creates a new, empty one. This can’t be undone.
dialog-confirm-warn-efipartfound-cancel = Go Back
dialog-confirm-warn-efipartfound-confirm = Erase and Install

# Installation
page-installation = Installing
page-installation-title = Installing
page-installation-desc = You can leave it for a while, but don’t turn off or unplug the computer.
page-installation-hint = Writing the system usually takes the longest
page-installation-hint-preflight = Nothing on your disks is changed until every check passes
page-installation-module = Running { $module } ({ $index } of { $total })
page-installation-module-selinux = Setting SELinux labels
page-installation-module-dracut = Regenerating the initramfs
page-installation-module-reinstall-kernel = Reinstalling the kernel
page-installation-module-grub2 = Setting up the boot loader
page-installation-module-cleanup-boot = Cleaning up the boot entries
page-installation-module-prepare-fedora = Preparing package sources
page-installation-module-efi-stub = Setting up the EFI boot entry
page-installation-module-initial-setup = Preparing the first start
page-installation-module-language = Setting the language
page-installation-module-hostname = Setting the computer name
page-installation-module-crypt-setup = Setting up disk encryption
page-installation-module-script = Running the configuration script
page-installation-module-fstab = Writing the disk table
page-installation-elapsed = { $time } elapsed
phase-preflight = Check the requirements
phase-disk = Prepare the disk
phase-disk-and-files = Prepare the disk and write the system
phase-files = Write the system
phase-system = Configure the system
phase-cleanup = Finish up
phase-state-done = Done
phase-state-active = In progress
phase-state-waiting = Waiting

# Checks before the installation
check-tools = Checking that the installer has the programs it needs
check-image = Checking that the system image is available
check-image-layout = Checking that the system image can be configured
check-definitions = Checking the partition layout
check-encryption = Checking that the disk can be encrypted
check-disk = Checking that the disk is free
check-space = Checking that the disk has enough space
check-environment = Checking the space and memory to work with
check-pending = Not checked yet
check-passed = Passed
check-failed = Failed

stage-extracting = Extracting files
stage-copying = Copying files
stage-initramfs = Regenerating the initramfs
stage-grub = Generating the boot loader defaults
stage-grub1 = Writing the boot loader configuration to the EFI partition
stage-grub2 = Writing the boot loader configuration
stage-biosgrub = Installing the BIOS boot loader
stage-kernel = Reinstalling the kernel
stage-selinux = Setting SELinux labels

# Completed
page-completed = Installed
page-completed-title = Installation complete
page-completed-desc = Restart to start using it. Remove the installation USB drive when the screen goes black.
page-completed-close = Stay in the Trial Desktop
page-completed-reboot = Restart
page-completed-reboot-failed = Couldn’t restart. Restart from the system menu instead.

# Failure
page-failure = Installation Failed
page-failure-title = The installation didn’t finish
page-failure-not-started = The installation had not started, and the disk was not changed.
page-failure-preflight = The checks before the installation found a problem. Nothing on your disks has been changed.
page-failure-disk = Something went wrong while preparing the disk. Its contents may already be erased.
page-failure-files = Something went wrong while writing the system. The disk has been erased and can’t start a system until you install again.
page-failure-system = Something went wrong while configuring the system. The system was written to the disk but not set up completely, so it may not work correctly. Installing again fixes it.
page-failure-custom = Something went wrong during the installation. Files on the selected partitions may have changed.
page-failure-unknown = Something went wrong during the installation. The contents of the disk may already be erased.
page-failure-details = Error details
page-failure-save-log = Save Log
page-failure-log-saved = Saved to { $path }
page-failure-log-failed = Couldn’t save the log
page-failure-retry = Install Again

# Unsupported computer
page-unsupported = Can’t Install
page-unsupported-title = { $distro } can’t be installed on this computer
err-no-bios = This computer started in legacy BIOS mode, and { $distro } needs UEFI. Switch to UEFI in the firmware settings, then open the installer again.
page-unsupported-quit = Quit Installer
