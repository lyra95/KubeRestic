FROM docker.io/library/rust:1.100.1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make
RUN rustup toolchain install 1.101.0 --profile minimal && rustup default 1.101.0
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --locked --release -p kuberestic-operator

FROM docker.io/library/debian:trixie-slim AS tools
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl bzip2 unzip
WORKDIR /tools
RUN curl -fsSL --retry 3 https://github.com/restic/restic/releases/download/v0.20.0/restic_0.20.0_linux_amd64.bz2 -o restic.bz2 \
    && echo '0ccd9fa7885074a24603b051e01bf9bd8b5e45d6a1791e9d9887e9e9372107f7  restic.bz2' | sha256sum -c - \
    && bunzip2 restic.bz2 && chmod 755 restic
RUN curl -fsSL --retry 3 https://downloads.rclone.org/v1.76.1/rclone-v1.76.1-linux-amd64.zip -o rclone.zip \
    && echo '76e009a1d5d9325eeec3f9e0f6140c48f7b06a8cc66cec4d8ce8f1024ffa6c31  rclone.zip' | sha256sum -c - \
    && unzip -j rclone.zip '*/rclone' && chmod 755 rclone

FROM docker.io/library/debian:trixie-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates tzdata coreutils \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/kuberestic-operator /usr/local/bin/
COPY --from=tools /tools/restic /tools/rclone /usr/local/bin/
COPY LICENSE licenses/restic-LICENSE licenses/rclone-COPYING /usr/share/doc/kuberestic/
RUN restic version && rclone version && test -x /usr/local/bin/kuberestic-operator
ENTRYPOINT ["/usr/local/bin/kuberestic-operator"]
