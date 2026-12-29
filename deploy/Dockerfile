# The node. Build from the folder above this one:
#   docker build -f deploy/Dockerfile -t skyechain-node .
FROM rust:1.100-slim-trixie AS build
WORKDIR /src
# .cargo holds flags every node must share; the code refuses to build without them.
COPY .cargo .cargo
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN mkdir /data && cargo build --release --locked --bin skyechain-node

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /src/target/release/skyechain-node /usr/local/bin/
COPY --from=build --chown=65532:65532 /data /data
USER nonroot
VOLUME /data
EXPOSE 26656 26657
ENTRYPOINT ["skyechain-node", "--dir", "/data"]
