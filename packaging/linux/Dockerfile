# The system the Ubuntu installer is built on, and where the desktop app is
# checked on Linux from a computer without the window libraries: Ubuntu 24.04,
# the oldest Ubuntu the deb is for, with the development files of the system's
# web view and toolkit, a virtual screen, and the current stable Rust.
# packaging/linux/in-docker.sh runs commands in it.
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -q \
    && apt-get install -y -q --no-install-recommends \
        build-essential ca-certificates curl dpkg-dev git pkg-config python3 \
        libgtk-3-dev libwebkit2gtk-4.1-dev xauth xvfb \
    && rm -rf /var/lib/apt/lists/*
# Rust goes where any user of the container can run it.
ENV RUSTUP_HOME=/opt/rust/rustup CARGO_HOME=/opt/rust/cargo PATH=/opt/rust/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable --component clippy,rustfmt \
    && chmod -R a+rX /opt/rust
