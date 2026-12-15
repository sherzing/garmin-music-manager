# The system the Arch package is built on: current Arch with makepkg's tools,
# Rust, and the system's web view and toolkit. packaging/arch/pkg-in-docker.sh
# uses it.
FROM archlinux:base-devel
RUN pacman -Syu --noconfirm --needed rust git python webkit2gtk-4.1 gtk3 \
    && pacman -Scc --noconfirm
