#!/bin/bash
set -x

# This script installs the templates and the desktop integration files,
# taking the root directory as an optional argument.

root=`realpath ${1-/}`

pushd templates
for dir in `ls -d */`; do
    install -Dd $root/usr/share/readymade/repart-cfgs/$dir
    for f in $dir/*.conf; do
        install -Dm644 $f $root/usr/share/readymade/repart-cfgs/$dir
    done
done
popd

install -Dpm644 data/com.fyralabs.Readymade.svg $root/usr/share/icons/hicolor/scalable/apps/com.fyralabs.Readymade.svg
install -Dpm644 data/com.fyralabs.Readymade.desktop $root/usr/share/applications/com.fyralabs.Readymade.desktop
install -Dpm644 data/com.fyralabs.pkexec.readymade.policy $root/usr/share/polkit-1/actions/com.fyralabs.pkexec.readymade.policy
install -Dpm644 crates/libreadymade/templates/ultramarine.toml $root/etc/readymade.toml
