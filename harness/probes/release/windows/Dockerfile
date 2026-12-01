# The x86-64 Linux image the Windows link candidates of #345 are probed in. Build with:
#   docker build --platform linux/amd64 --cpus 2 -t kartta-win-probe:1 <this dir>
# Debian trixie carries binutils 2.44, GCC 14.2 and mingw-w64 12.0, the floor rustc's windows-gnu page states.
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix gcc-mingw-w64-ucrt64 mingw-w64-tools \
    clang lld llvm wine wine64 ca-certificates curl xz-utils make git binutils
RUN curl -fsSL -o /tmp/rustup-init https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-unknown-linux-gnu/rustup-init \
    && chmod +x /tmp/rustup-init \
    && RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo /tmp/rustup-init -y --no-modify-path --profile minimal \
       --default-toolchain 1.99.1 --target x86_64-pc-windows-gnu --target x86_64-pc-windows-msvc \
       --target x86_64-pc-windows-gnullvm
RUN curl -fsSL https://go.dev/dl/go1.27.3.linux-amd64.tar.gz | tar -xzC /opt
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
ENV PATH=/opt/cargo/bin:/opt/go/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
