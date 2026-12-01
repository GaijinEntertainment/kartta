#!/bin/zsh
# usage: proof-linux.sh <worktree> <step>...
# Steps: control-arm64 musl-arm64 gnu-amd64 musl-amd64. Each runs what release.yml runs, on 2 cores, in a container,
# with a named volume as the target directory. Volumes: kartta136-*.
wt=$1; shift
floor_host=debian:10.13-slim@sha256:bb3dc79fddbca7e8903248ab916bb775c96ec61014b3d02b4f06043b604726dc
musl=rust:1.99.1-alpine3.24@sha256:7e9e2d068a107a2adafd19930011178d14a78326053cd4c3a9f7ad3fd049557d
gnu_amd64=quay.io/pypa/manylinux_2_28_x86_64@sha256:7e41b1c7fd64dfc69703a1124b43c404382973ee06ec5d764b85c34d2221fded
gnu_arm64=quay.io/pypa/manylinux_2_28_aarch64@sha256:54b271d9562a3686298880df05367909e949ed317e7b1b79b59c696d75f78676
limits=(--cpus 2 -e CARGO_BUILD_JOBS=2 -e CARGO_TARGET_DIR=/t -v "$wt:/src:ro" -w /src)

report() { # volume image
  docker run --rm --cpus 2 -v "$1:/t:ro" "$2" sh -c 'ls -la /t/artifacts'
}

for step in "$@"; do
  print "=== $step $(date +%T)"
  case $step in
    control-arm64)
      # The same floor job on a build in a newer image, which must refuse it.
      docker run --rm "${limits[@]}" -v kartta136-rust-arm64:/cr -e RUSTUP_HOME=/cr/rustup -e CARGO_HOME=/cr/cargo \
        -v kartta136-t-arm64-ctl:/t kartta-linux-gates:1.99.1 \
        sh -c 'rm -f /t/artifacts/kartta-*.tar.gz
          PATH=/cr/cargo/bin:$PATH exec scripts/dist.sh aarch64-unknown-linux-gnu' 2>&1 | tail -2
      docker run --rm --cpus 2 -v kartta136-t-arm64-ctl:/t -v "$wt:/src:ro" -w /src "$gnu_arm64" sh -c \
        'rm -rf /t/floor; mkdir -p /t/floor; tar -xzf /t/artifacts/kartta-mcp-*.tar.gz -C /t/floor --strip-components=1; scripts/glibc-floor.sh aarch64-unknown-linux-gnu 2.28 /t/artifacts/kartta-ffi-*.tar.gz /t/floor; echo control-floor=$?; objdump -T /t/floor/kartta-mcp | grep -o "GLIBC_[0-9.]*" | sort -uV | tr "\n" " "; echo; ldd --version | head -1; printf "#include \"kartta.h\"\nint main(void){return kartta_abi_version()!=1;}\n" | cc -I/t/floor -o /t/floor/abi -x c - -x none /t/floor/libkartta_ffi.a -lgcc_s -lrt -lpthread -lm -ldl 2>&1 | tail -4; echo control-link=${PIPESTATUS:-$?}'
      docker run --rm --cpus 2 -v kartta136-t-arm64-ctl:/t:ro "$floor_host" sh -c '/t/floor/kartta-mcp --version; echo control-host=$?'
      ;;
    musl-arm64)
      time docker run --rm "${limits[@]}" -v kartta136-t-arm64-musl:/t "$musl" \
        sh -c 'rm -f /t/artifacts/kartta-*.tar.gz; exec scripts/dist.sh aarch64-unknown-linux-musl' 2>&1 | tail -3
      report kartta136-t-arm64-musl "$musl"
      ;;
    gnu-amd64)
      docker run --rm --cpus 2 --platform linux/amd64 -v kartta136-rust-amd64:/r -e RUSTUP_HOME=/r/rustup \
        -e CARGO_HOME=/r/cargo -v "$wt:/src:ro" -w /src rust:1.99.1-bookworm sh -c \
        'curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none 2>&1 | tail -1; /r/cargo/bin/rustup toolchain install 2>&1 | tail -1'
      time docker run --rm --platform linux/amd64 "${limits[@]}" -v kartta136-rust-amd64:/cr -e RUSTUP_HOME=/cr/rustup \
        -e CARGO_HOME=/cr/cargo -v kartta136-t-amd64-gnu:/t "$gnu_amd64" \
        sh -c 'rm -f /t/artifacts/kartta-*.tar.gz
          PATH=/cr/cargo/bin:$PATH exec scripts/dist.sh x86_64-unknown-linux-gnu' 2>&1 | tail -3
      docker run --rm --platform linux/amd64 --cpus 2 -v kartta136-t-amd64-gnu:/t -v "$wt:/src:ro" -w /src "$gnu_amd64" \
        sh -c 'rm -rf /t/floor; mkdir -p /t/floor; tar -xzf /t/artifacts/kartta-mcp-*.tar.gz -C /t/floor --strip-components=1; scripts/glibc-floor.sh x86_64-unknown-linux-gnu 2.28 /t/artifacts/kartta-ffi-*.tar.gz /t/floor; echo floor=$?; objdump -p /t/floor/kartta-mcp | grep NEEDED; objdump -T /t/floor/kartta-mcp | grep -o "GLIBC_[0-9.]*" | sort -uV | tr "\n" " "; echo; objdump -T /t/floor/kartta-mcp | grep -E "GLIBC_2\.(1[89]|2[0-9]|3)"'
      docker run --rm --platform linux/amd64 --cpus 2 -v kartta136-t-amd64-gnu:/t:ro "$floor_host" \
        sh -c '/t/floor/kartta-mcp --version; echo mcp=$?; /t/floor/kartta-abi; echo abi=$?'
      report kartta136-t-amd64-gnu "$gnu_amd64"
      ;;
    musl-amd64)
      time docker run --rm --platform linux/amd64 "${limits[@]}" -v kartta136-t-amd64-musl:/t "$musl" \
        sh -c 'rm -f /t/artifacts/kartta-*.tar.gz; exec scripts/dist.sh x86_64-unknown-linux-musl' 2>&1 | tail -3
      report kartta136-t-amd64-musl "$musl"
      ;;
  esac
done
print "=== done $(date +%T)"
