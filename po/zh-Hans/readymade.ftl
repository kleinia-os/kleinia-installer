# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at http://mozilla.org/MPL/2.0/.

next = 继续

# 窗口
window-title = 安装 { $distro }
quit-title = 退出安装？
quit-body = 磁盘还没有被抹掉。可以从应用列表的 Kleinia 文件夹重新打开安装器。
quit-stay = 继续安装
quit-leave = 退出安装
quit-busy-title = 现在不能退出
quit-busy-body = 正在写入磁盘，中断后电脑可能无法启动。
quit-busy-ok = 知道了

# 语言
page-language = 语言
page-language-greeting = 欢迎
page-language-search-lang = 搜索语言
page-language-none = 没有找到这种语言

# 欢迎
page-welcome = 欢迎
page-welcome-desc = 安装到这台电脑，或者先试用。试用不会改动磁盘上的任何内容。
page-welcome-try = 先试用
page-welcome-install = 安装 { $distro }

# 磁盘
page-destination = 磁盘
page-destination-title = 安装到哪个磁盘？
page-destination-subtitle = 所选磁盘上的内容会被全部清除
page-destination-subtitle-custom = 选择要使用的分区所在的磁盘
page-destination-scanning = 正在查找磁盘…
page-destination-no-disk = 没有找到可用的磁盘
page-destination-no-disk-desc = 请检查硬盘是否接好。部分电脑需要先在 BIOS 里把存储模式改为 AHCI。
page-destination-scan-failed = 无法查找磁盘
page-destination-rescan = 重新查找
disk-has-os = 现有系统：{ $os }
disk-no-os = 没有发现其他系统
disk-mounted-at = 正在使用，已挂载到 { $mountpoint }
disk-open = 正在被其他应用使用

# 暂时不能安装的磁盘
problem-title = { $disk } 正在使用
problem-mounted = 卸载后就能选择它，里面的内容暂时不受影响。
problem-mounted-at = 已挂载到 { $mountpoint }。卸载后才能继续，里面的内容暂时不受影响。
problem-open = 关闭这些应用后才能继续：{ $processes }
problem-check-failed = 无法确认 { $disk } 是否正在使用
problem-unmount = 卸载
problem-unmounted = 已卸载 { $disk }
problem-unmount-failed = 无法卸载 { $disk }

# 安装方式
page-installationtype = 安装方式
page-installationtype-title = 要怎样安装？
page-installationtype-entire = 使用整个磁盘
page-installationtype-entire-desc = 抹掉磁盘并自动完成所有设置
page-installationtype-chromebook = Chromebook
page-installationtype-chromebook-desc = 抹掉磁盘，并加入 Chromebook 需要的引导程序
page-installationtype-custom = 自定义分区
page-installationtype-custom-desc = 自己选择要使用的现有分区
page-installationtype-dual = 与其他系统共存
page-installationtype-dual-desc = 暂不可用

# 自定义分区
page-installcustom = 自定义分区
page-installcustom-title = 使用哪些分区？
page-installcustom-subtitle = 分区会按原样使用，不会格式化
page-installcustom-tool = 打开分区工具…
page-installcustom-tool-title = 分区工具
page-installcustom-tool-none = 没有安装分区工具
page-installcustom-tool-failed = 无法打开 { $tool }
page-installcustom-add = 添加分区…
page-installcustom-need-root = 添加一个挂载到 / 的分区后才能继续
installtype-edit-mp = 编辑
installtype-rm-mp = 移除
dialog-mp-title = 分区
dialog-mp-part = 分区
dialog-mp-at = 用途
dialog-mp-path = 挂载点
dialog-mp-opts = 挂载选项
dialog-mp-save = 保存
dialog-mp-no-parts = 没有找到分区
dialog-mp-parts-failed = 无法读取分区
parttype-root = 系统（{ $path }）
parttype-extendedboot = 引导程序（{ $path }）
parttype-esp = EFI 系统分区（{ $path }）
parttype-home = 个人文件（{ $path }）
parttype-var = 可变数据（{ $path }）
parttype-other = 其他挂载点

# 加密
page-encryption = 磁盘加密
page-encryption-title = 要加密磁盘吗？
page-encryption-subtitle = 加密后，电脑丢失或硬盘被取走时，别人无法读取内容
page-encryption-switch = 加密磁盘
page-encryption-switch-desc = 每次启动时需要解锁
page-encryption-tpm = 由这台电脑自动解锁
page-encryption-tpm-desc = 使用 TPM 安全芯片，平时启动不用输入密码
page-encryption-password = 加密密码
page-encryption-repeat = 再输入一次
page-encryption-strength = 密码强度
page-encryption-hint-empty = 至少 8 个字符
page-encryption-hint-short = 还差 { $missing } 个字符
page-encryption-hint-mismatch = 两次输入的密码不一致
page-encryption-hint-repeat = 请再输入一次相同的密码
page-encryption-hint-fair = 可以使用，更长会更安全
page-encryption-hint-strong = 密码强度很好
page-encryption-warning = 请保管好密码。忘记后，任何人都无法恢复磁盘里的内容。

# 主机名
page-hostname = 主机名
page-hostname-title = 给这台电脑起个名字
page-hostname-subtitle = 网络上的其他设备会看到这个名字。留空则使用默认值。
page-hostname-entry = 电脑名称
page-hostname-hint-invalid = 只能使用 1 到 63 个字母、数字或连字符，并以字母或数字开头和结尾。

# 确认
page-confirmation = 确认
page-confirmation-title = 抹掉 { $disk } 并安装？
page-confirmation-title-custom = 安装到所选分区？
page-confirmation-os-title = { $os } 和其中的文件会被永久删除
page-confirmation-os-body = 开始之后无法撤销。请确认重要文件已经备份到其他磁盘。
page-confirmation-erase-note = 磁盘上的内容会被永久删除，开始之后无法撤销。
page-confirmation-custom-note = 这些分区上的现有文件可能会被覆盖，开始之后无法撤销。
page-confirmation-system = 系统
page-confirmation-disk = 磁盘
page-confirmation-type = 安装方式
page-confirmation-hostname = 电脑名称
page-confirmation-hostname-default = 默认
page-confirmation-partitions = 分区
page-confirmation-encryption = 磁盘加密
page-confirmation-encryption-off = 不加密
page-confirmation-encryption-tpm = 开启，自动解锁
page-confirmation-encryption-password = 开启，启动时输入密码
page-confirmation-erase = 抹掉并安装
page-confirmation-install = 安装

dialog-confirm-warn-efipartfound-title = 这块盘上的 EFI 分区将被抹掉
dialog-confirm-warn-efipartfound-desc = { $disk } 上有一个 EFI 分区，抹掉整块盘会连同其余内容一起清除它，再新建一个空白的。这个操作无法撤销。
dialog-confirm-warn-efipartfound-cancel = 返回
dialog-confirm-warn-efipartfound-confirm = 抹掉并安装

# 安装中
page-installation = 正在安装
page-installation-title = 正在安装
page-installation-desc = 可以离开一会儿，但不要关机或拔掉电源。
page-installation-hint = 写入系统通常最久
page-installation-hint-preflight = 全部检查通过之前，磁盘上的内容不会被改动
page-installation-module = 正在运行 { $module }（{ $index }/{ $total }）
page-installation-module-selinux = 正在设置 SELinux 标签
page-installation-module-dracut = 正在重新生成 initramfs
page-installation-module-reinstall-kernel = 正在重新安装内核
page-installation-module-grub2 = 正在配置引导程序
page-installation-module-cleanup-boot = 正在清理多余的启动项
page-installation-module-prepare-fedora = 正在准备软件源
page-installation-module-efi-stub = 正在设置 EFI 启动项
page-installation-module-initial-setup = 正在准备首次启动
page-installation-module-language = 正在设置系统语言
page-installation-module-hostname = 正在设置电脑名称
page-installation-module-crypt-setup = 正在配置磁盘加密
page-installation-module-script = 正在运行配置脚本
page-installation-module-fstab = 正在写入磁盘挂载表
page-installation-elapsed = 已用 { $time }
phase-preflight = 检查安装条件
phase-disk = 准备磁盘
phase-disk-and-files = 准备磁盘并写入系统
phase-files = 写入系统
phase-system = 配置系统
phase-cleanup = 完成设置
phase-state-done = 已完成
phase-state-active = 进行中
phase-state-waiting = 等待中

# 安装前的检查
check-tools = 正在检查安装器需要的程序是否齐全
check-image = 正在检查系统镜像是否可用
check-image-layout = 正在检查系统镜像能否完成设置
check-definitions = 正在检查分区方案
check-encryption = 正在检查磁盘能否加密
check-disk = 正在检查磁盘是否空闲
check-space = 正在检查磁盘空间是否够用
check-environment = 正在检查运行安装所需的空间和内存
check-pending = 尚未检查
check-passed = 已通过
check-failed = 失败

stage-extracting = 正在解压文件
stage-copying = 正在复制文件
stage-initramfs = 正在重新生成 initramfs
stage-grub = 正在生成引导程序默认配置
stage-grub1 = 正在把引导配置写入 EFI 分区
stage-grub2 = 正在写入引导配置
stage-biosgrub = 正在安装 BIOS 引导程序
stage-kernel = 正在重新安装内核
stage-selinux = 正在设置 SELinux 标签

# 完成
page-completed = 安装完成
page-completed-title = 安装完成
page-completed-desc = 重新启动后就能开始使用。看到黑屏时，请拔掉安装 U 盘。
page-completed-close = 留在试用桌面
page-completed-reboot = 重新启动
page-completed-reboot-failed = 无法重新启动。请从系统菜单重新启动。

# 失败
page-failure = 安装失败
page-failure-title = 没有安装成功
page-failure-not-started = 安装还没有开始，磁盘上的内容没有改动。
page-failure-preflight = 安装前的检查发现了问题，磁盘上的内容没有任何改动。
page-failure-disk = 准备磁盘时出错。磁盘上的内容可能已经被清除。
page-failure-files = 写入系统时出错。磁盘内容已被清除，重新安装后才能从它启动。
page-failure-system = 配置系统时出错。系统已写入磁盘，但还没有完成设置，可能无法正常使用。重新安装即可。
page-failure-custom = 安装过程中出错。所选分区上的文件可能已经改动。
page-failure-unknown = 安装过程中出错。磁盘上的内容可能已经被清除。
page-failure-details = 错误详情
page-failure-save-log = 保存日志
page-failure-log-saved = 已保存到 { $path }
page-failure-log-failed = 无法保存日志
page-failure-retry = 重新安装

# 不支持的电脑
page-unsupported = 无法安装
page-unsupported-title = 这台电脑无法安装 { $distro }
err-no-bios = 这台电脑以旧式 BIOS 模式启动，而 { $distro } 需要 UEFI。请在固件设置里改为 UEFI 启动，再重新打开安装器。
page-unsupported-quit = 退出安装器
