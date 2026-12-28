########################################################################
# xcp-tooling: build, test and housekeeping from the repository root
#
# The reference servers live in server-reference: the C one (CMake) builds
# into server-reference/c/build, the Rust one into server-reference/rust/target.
# server-c/ and server-rust/ are the two demo servers (same signals, same
# calibrations) for `make run-demo-c` / `make run-demo-rust`; the client tools
# (Rust, cargo) build into client/target.
# `make deb` packs the host tools into a .deb, `make win` into a Windows
# installer. `make help` lists the targets.
#
# Variables:
#   BUILD_TYPE  CMake build type of the server (default: RelWithDebInfo)
#   PORT        TCP and UDP port of the demo ECU (default: 5555)
#   PREFIX      where `make install` puts the tools (default: ~/.local)
#   DEB_PREFIX  prefix of the host tools inside the .deb (default: /opt/xcp-tools)
#   RPI_ARCH    architecture of `make deb-rpi`: arm64 (default) or armhf
#   DOCKER      the container command for `make deb-rpi` (default: docker)
#   CMAKE, CARGO  the commands to use
########################################################################

CMAKE      ?= cmake
CARGO      ?= cargo
BUILD_TYPE ?= RelWithDebInfo
PORT       ?= 5555
PREFIX     ?= $(HOME)/.local
DEB_PROJ   ?= xcp-tools
DEB_PREFIX ?= /opt/xcp-tools
DEB_DEST   ?= build/deb
WIN_DEST   ?= build/win
RPI_ARCH   ?= arm64
DOCKER     ?= docker
RPI_IMAGE  ?= xcp-tooling-rpi

# Programs end in .exe on Windows, where vcan-rs provides the CAN interfaces.
WINDOWS      := $(findstring _NT,$(shell uname -s))
EXE          := $(if $(WINDOWS),.exe)
ifdef WINDOWS
# Git Bash passes MSYS2's make no TMP; link.exe then writes to C:\WINDOWS.
export TMP  := $(or $(TMP),$(shell cygpath -w /tmp))
export TEMP := $(TMP)
endif
# An absolute path as the programs read it: C:/... on Windows.
native = $(if $(WINDOWS),$(shell cygpath -m '$(abspath $(1))'),$(abspath $(1)))

SERVER_DIR   := server-reference/c
SERVER_BUILD := $(SERVER_DIR)/build
RUST_DIR     := server-reference/rust
DEMO_C_DIR   := server-c
DEMO_C_BIN   := $(DEMO_C_DIR)/build/xcp_demo_c$(EXE)
DEMO_C_A2L   := $(DEMO_C_DIR)/demo.a2l
DEMO_R_DIR   := server-rust
DEMO_R_BIN   := $(DEMO_R_DIR)/target/release/xcp-demo-rust$(EXE)
DEMO_R_A2L   := $(DEMO_R_DIR)/demo.a2l
A2L_TOOL     := client/target/release/xcp-a2l$(EXE)
DEMO_BIN     := $(SERVER_BUILD)/xcp_demo$(EXE)
RUST_DEMO    := $(RUST_DIR)/target/release/examples/posix_demo$(EXE)
SIGNALS      := $(RUST_DIR)/target/release/examples/signals_can$(EXE)
SIGNALS_A2L  := $(RUST_DIR)/xcp-server/examples/signals_can.a2l
CAN_IF       ?= vcan0
CLIENT_DIR   := client
GUI_BUNDLE   := $(CLIENT_DIR)/target/bundle
GUI_FILES    := $(A2L_TOOL) $(CLIENT_DIR)/target/release/xcp-client$(EXE) $(DEMO_C_BIN) $(DEMO_R_BIN)

.DEFAULT_GOAL := help

.PHONY: a2l-tool gui help all build server server-rust client test test-server \
        test-server-rust test-client test-demo demo demo-rust signals demo-signals vcan run run-gui run-demo-c run-demo-rust run-client-c run-client-rust demo-c demo-rust-server test-demo install uninstall deb deb-install deb-rpi win setup \
        fmt fmt-check lint check submodules clean

help: ## List the targets
	@awk 'BEGIN { FS = ":.*## " } /^[a-zA-Z0-9_-]+:.*## / { printf "  %-17s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)

########################################################################
# Build
########################################################################

all: build ## The same as build

build: server server-rust client gui ## Build both servers, the client tools and the GUI

server: ## Build the C server, its tests and the demo ECU (server-reference/c/build)
	$(CMAKE) -S $(SERVER_DIR) -B $(SERVER_BUILD) -DCMAKE_BUILD_TYPE=$(BUILD_TYPE)
	$(CMAKE) --build $(SERVER_BUILD)

server-rust: ## Build the Rust server and its demo ECUs (server-reference/rust/target/release)
	cd $(RUST_DIR) && $(CARGO) build --release --all-features --examples

client: ## Build xcp-a2l and xcp-client, optimised (client/target/release)
	cd $(CLIENT_DIR) && $(CARGO) build --release --workspace --exclude xcp-gui

# An unchanged file is not copied again, so that it does not rebuild the GUI.
gui: client demo-c demo-rust-server ## Build xcp-gui with all the tools inside it, as one program
	mkdir -p $(GUI_BUNDLE)
	put() { cmp -s "$$1" "$(GUI_BUNDLE)/$$2" || cp "$$1" "$(GUI_BUNDLE)/$$2"; }; \
	for tool in $(GUI_FILES); do put $$tool $$(basename $$tool) || exit 1; done; \
	put $(DEMO_C_A2L) xcp_demo_c.a2l && put $(DEMO_R_A2L) xcp-demo-rust.a2l
	cd $(CLIENT_DIR) && XCP_GUI_BUNDLE='$(call native,$(GUI_BUNDLE))' $(CARGO) build --release -p xcp-gui

########################################################################
# Test
########################################################################

test: test-server test-server-rust test-client test-demo ## Run every test

test-server: server ## Run the server's tests (ctest), and the Rust master against the demo ECU
	ctest --test-dir $(SERVER_BUILD) --output-on-failure
	cd $(CLIENT_DIR) && XCP_DEMO='$(call native,$(DEMO_BIN))' $(CARGO) test -p xcp-proto --test demo_ecu

test-server-rust: server-rust ## Test the Rust server: against the C core, its transports, the demo ECU
	cd $(RUST_DIR) && $(CARGO) test --release --all-features
	python3 $(SERVER_DIR)/tests/test_demo.py $(RUST_DEMO)
	cd $(CLIENT_DIR) && XCP_DEMO='$(call native,$(RUST_DEMO))' $(CARGO) test -p xcp-proto --test demo_ecu

test-client: ## Run the client workspace's tests (cargo test)
	cd $(CLIENT_DIR) && $(CARGO) test --workspace

test-demo: ## Run both demo servers' tests
	$(CMAKE) -S $(DEMO_C_DIR) -B $(DEMO_C_DIR)/build -DCMAKE_BUILD_TYPE=$(BUILD_TYPE)
	$(CMAKE) --build $(DEMO_C_DIR)/build
	ctest --test-dir $(DEMO_C_DIR)/build --output-on-failure
	cd $(DEMO_R_DIR) && $(CARGO) test --release

########################################################################
# Run
########################################################################

demo: server ## Run the demo ECU on TCP and UDP port PORT (stop with Ctrl-C)
	$(DEMO_BIN) $(PORT)

demo-rust: server-rust ## The same demo ECU from the Rust server
	$(RUST_DEMO) $(PORT)

signals: ## Build the CAN signals server and regenerate its A2L
	cd $(RUST_DIR) && CARGO_PROFILE_RELEASE_DEBUG=true $(CARGO) build --release --example signals_can --features std
	cd $(CLIENT_DIR) && $(CARGO) build --release -p xcp-a2l
	$(A2L_TOOL) --elf $(SIGNALS) --a2l $(SIGNALS_A2L) --out $(SIGNALS_A2L)

ifdef WINDOWS
vcan:
	@echo 'CAN_IF=$(CAN_IF) must be started in vcan-rs, with vcan-gateway running'
else
vcan: ## Create and bring up the virtual CAN interface CAN_IF (needs sudo)
	ip link show $(CAN_IF) >/dev/null 2>&1 || sudo ip link add dev $(CAN_IF) type vcan
	sudo ip link set up $(CAN_IF)
endif

demo-signals: signals ## Run the sine/square/sawtooth + LED server on CAN_IF (default vcan0)
	$(SIGNALS) $(CAN_IF)

a2l-tool:
	cd $(CLIENT_DIR) && $(CARGO) build --release -p xcp-a2l

demo-c: a2l-tool ## Build the C demo server (server-c/) and write server-c/demo.a2l
	$(CMAKE) -S $(DEMO_C_DIR) -B $(DEMO_C_DIR)/build -DCMAKE_BUILD_TYPE=$(BUILD_TYPE)
	$(CMAKE) --build $(DEMO_C_DIR)/build
	$(A2L_TOOL) --elf $(DEMO_C_BIN) --map $(DEMO_C_DIR)/build/xcp_demo_c.map --out $(DEMO_C_A2L)

demo-rust-server: a2l-tool ## Build the Rust demo server (server-rust/) and write server-rust/demo.a2l
	cd $(DEMO_R_DIR) && $(CARGO) build --release
	$(A2L_TOOL) --elf $(DEMO_R_BIN) --out $(DEMO_R_A2L)

run-demo-c: vcan demo-c ## Bring up CAN_IF and run the C demo server (waves + counters)
	@echo 'Client: make run-client-c'
	$(DEMO_C_BIN) $(CAN_IF)

run-demo-rust: vcan demo-rust-server ## Bring up CAN_IF and run the Rust demo server (waves + counters)
	@echo 'Client: make run-client-rust'
	$(DEMO_R_BIN) $(CAN_IF)

run-client-c: ## Run xcp-client on CAN_IF against the C demo server (server-c/client.toml)
	$(CARGO) run --release --manifest-path $(CLIENT_DIR)/Cargo.toml -p xcp-client -- --config '$(call native,server-c/client.toml)'

run-client-rust: ## Run xcp-client on CAN_IF against the Rust demo server (server-rust/client.toml)
	$(CARGO) run --release --manifest-path $(CLIENT_DIR)/Cargo.toml -p xcp-client -- --config '$(call native,server-rust/client.toml)'

run-gui: gui ## Run the front end of all the tools (xcp-gui); BUILD=<folder> opens a build folder
	$(CLIENT_DIR)/target/release/xcp-gui $(if $(BUILD),'$(call native,$(BUILD))')

run: ## Run the desktop client (xcp-client); A2L=<file> loads it at startup
	$(CARGO) run --release --manifest-path $(CLIENT_DIR)/Cargo.toml -p xcp-client -- $(if $(A2L),--a2l '$(call native,$(A2L))')

install: gui ## Install xcp-a2l, xcp-client and xcp-gui into PREFIX/bin (default ~/.local/bin)
	install -d "$(PREFIX)/bin"
	install -m 0755 $(CLIENT_DIR)/target/release/xcp-a2l$(EXE) "$(PREFIX)/bin/xcp-a2l$(EXE)"
	install -m 0755 $(CLIENT_DIR)/target/release/xcp-client$(EXE) "$(PREFIX)/bin/xcp-client$(EXE)"
	install -m 0755 $(CLIENT_DIR)/target/release/xcp-gui$(EXE) "$(PREFIX)/bin/xcp-gui$(EXE)"

uninstall: ## Remove xcp-a2l, xcp-client and xcp-gui from PREFIX/bin (default ~/.local/bin)
	rm -f "$(PREFIX)/bin/xcp-a2l$(EXE)" "$(PREFIX)/bin/xcp-client$(EXE)" "$(PREFIX)/bin/xcp-gui$(EXE)"

deb: client demo-c demo-rust-server ## Build a .deb named {proj}-{tag}_{date}{time}[+dirty].deb
	DEMO_C_DIR='$(abspath $(DEMO_C_DIR))' DEMO_RUST_DIR='$(abspath $(DEMO_R_DIR))' DEB_PREFIX='$(DEB_PREFIX)' DEB_DEST='$(abspath $(DEB_DEST))' CLIENT_DIR='$(abspath $(CLIENT_DIR))' packaging/deb.sh

deb-install: deb ## Install the .deb from make deb with sudo apt install
	deb=$$(ls -1t "$(abspath $(DEB_DEST))/$(DEB_PROJ)"-*.deb | head -n 1); \
	test -n "$$deb" || { echo "no .deb in $(DEB_DEST)" >&2; exit 1; }; \
	sudo apt install "$$deb"

deb-rpi: ## Cross-build the .deb for a Raspberry Pi in Docker (RPI_ARCH=arm64|armhf, build/deb-rpi)
	$(DOCKER) build -t $(RPI_IMAGE) -f packaging/rpi.Dockerfile packaging
	$(DOCKER) run --rm -u $$(id -u):$$(id -g) -v '$(CURDIR)':/src -w /src \
		-e RPI_ARCH=$(RPI_ARCH) -e DEB_PREFIX='$(DEB_PREFIX)' -e BUILD_TYPE=$(BUILD_TYPE) \
		$(RPI_IMAGE) packaging/deb-rpi.sh

win: gui ## Build the standalone programs and an installer for C:\e200-toolchain (build/win, needs NSIS)
	GUI_BUNDLE='$(abspath $(GUI_BUNDLE))' CLIENT_DIR='$(abspath $(CLIENT_DIR))' WIN_DEST='$(abspath $(WIN_DEST))' sh packaging/win.sh

########################################################################
# Housekeeping
########################################################################

setup: submodules ## Prepare a fresh checkout: submodules, rustfmt and clippy
	rustup component add rustfmt clippy

fmt: ## Format the Rust code (cargo fmt)
	cd $(CLIENT_DIR) && $(CARGO) fmt --all
	cd $(RUST_DIR) && $(CARGO) fmt --all
	cd $(DEMO_R_DIR) && $(CARGO) fmt

fmt-check: ## Fail if the Rust code is not formatted
	cd $(CLIENT_DIR) && $(CARGO) fmt --all -- --check
	cd $(RUST_DIR) && $(CARGO) fmt --all -- --check

lint: ## Run clippy on the Rust workspaces, warnings as errors
	cd $(CLIENT_DIR) && $(CARGO) clippy --workspace --all-targets -- -D warnings
	cd $(RUST_DIR) && $(CARGO) clippy --workspace --all-targets --all-features -- -D warnings
	cd $(RUST_DIR) && $(CARGO) clippy --workspace --no-default-features -- -D warnings

check: fmt-check lint test ## What to run before a commit: format check, lint, tests

submodules: ## Fetch the git submodules (.cursor/rules)
	git submodule update --init --recursive

clean: ## Remove the reference builds, the demo builds, client/target, the .deb and the installer
	rm -rf $(SERVER_BUILD) $(DEB_DEST) $(WIN_DEST)
	cd $(RUST_DIR) && $(CARGO) clean
	cd $(CLIENT_DIR) && $(CARGO) clean
	rm -rf $(DEMO_C_DIR)/build
	cd $(DEMO_R_DIR) && $(CARGO) clean
