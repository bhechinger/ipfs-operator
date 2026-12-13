{
  description = "IPFS operator images and Helm chart";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Intel macOS support ended in unstable; retain the existing development shell.
    nixpkgs-darwin.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
    flake-parts.url = "github:hercules-ci/flake-parts";
    nix-oci = {
      url = "github:Dauliac/nix-oci";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.flake-parts.follows = "flake-parts";
    };
  };

  outputs =
    inputs@{
      self,
      flake-parts,
      nix-oci,
      ...
    }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      imports = [ nix-oci.modules.flake.nix-oci ];
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      oci.enabled = true;

      perSystem =
        {
          config,
          lib,
          pkgs,
          system,
          ...
        }:
        let
          version = (builtins.fromTOML (builtins.readFile ./crates/operator/Cargo.toml)).package.version;
          linuxSystems = [
            "x86_64-linux"
            "aarch64-linux"
          ];
          workspace = pkgs.rustPlatform.buildRustPackage {
            pname = "ipfs-operator";
            inherit version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./crates
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [
              "--workspace"
              "--bins"
            ];
            cargoTestFlags = [ "--workspace" ];
            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.protobuf
            ];
            buildInputs = [ pkgs.zstd ] ++ lib.optionals pkgs.stdenv.hostPlatform.isDarwin [ pkgs.libiconv ];
            outputs = [
              "out"
              "bootstrapWeb"
              "crdgen"
            ];
            postInstall = ''
              mkdir -p "$bootstrapWeb/bin" "$crdgen/bin"
              mv "$out/bin/bootstrap-web" "$bootstrapWeb/bin/"
              mv "$out/bin/crdgen" "$crdgen/bin/"
            '';
            meta.mainProgram = "controller";
          };
          binaries = {
            ipfs-operator = workspace;
            bootstrap-web = workspace.bootstrapWeb // {
              meta.mainProgram = "bootstrap-web";
            };
            crdgen = workspace.crdgen // {
              meta.mainProgram = "crdgen";
            };
          };
          components = [
            "ipfs-operator"
            "bootstrap-web"
          ];
        in
        {
          _module.args.pkgs = import (
            if system == "x86_64-darwin" then inputs.nixpkgs-darwin else inputs.nixpkgs
          ) { inherit system; };

          packages =
            binaries
            // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux (
              lib.genAttrs (map (name: "oci-multiarch-${name}") components) (
                attr:
                let
                  name = lib.removePrefix "oci-multiarch-" attr;
                in
                config.lib.oci.mkMultiArchOCILayout {
                  perSystemConfig = config.oci;
                  containerId = name;
                  images = lib.genAttrs linuxSystems (
                    target: "${self.packages.${target}."oci-${name}"}/manifest.json"
                  );
                }
              )
              // {
                helm-chart =
                  pkgs.runCommand "ipfs-operator-chart-${version}"
                    {
                      inherit version;
                      nativeBuildInputs = [
                        pkgs.kubernetes-helm
                        (pkgs.python3.withPackages (p: [ p.pyyaml ]))
                      ];
                    }
                    ''
                      cp -r ${./charts/ipfs-operator} chart
                      chmod -R u+w chart
                      ${binaries.crdgen}/bin/crdgen > chart/templates/ipfsnodes.4amlunch.net.yaml
                      mkdir -p "$out"
                      helm package chart --version ${version} --app-version ${version} --destination "$out"
                      python ${./tests/check-chart.py} "$out/ipfs-operator-chart-${version}.tgz" ${version}
                    '';
              }
            );

          oci.containers = lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux (
            lib.genAttrs components (name: {
              package = binaries.${name};
              entrypoint = [ "${binaries.${name}}/bin/${binaries.${name}.meta.mainProgram}" ];
              name = "wonko/${name}";
              registry = "docker.io";
              tags = [
                version
                "latest"
              ];
              push = true;
              isRoot = true;
              environment.SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
              multiArch.systems = linuxSystems;
            })
          );

          devShells = {
            default = pkgs.mkShell {
              RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
              packages = [
                pkgs.nil
                pkgs.nixd
                pkgs.apacheHttpd
                pkgs.libiconv
                pkgs.cargo
                pkgs.rustc
                pkgs.rust-analyzer
                pkgs.pkg-config
                pkgs.protobuf
                pkgs.zstd
              ];
              inputsFrom = lib.optionals pkgs.stdenv.hostPlatform.isLinux [ config.devShells.ci ];
            };
          }
          // lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            ci = pkgs.mkShell {
              packages = [
                config.oci.packages.skopeo
                pkgs.regctl
                pkgs.kubernetes-helm
                pkgs.jq
                pkgs.shellcheck
                pkgs.actionlint
                (pkgs.python3.withPackages (p: [ p.pyyaml ]))
              ];
            };
          };

          checks = lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux (
            lib.genAttrs (map (name: "image-${name}") components) (
              attr:
              let
                name = lib.removePrefix "image-" attr;
              in
              pkgs.runCommand attr
                {
                  nativeBuildInputs = [
                    config.oci.packages.skopeo
                    pkgs.jq
                    pkgs.umoci
                  ];
                }
                ''
                  skopeo --insecure-policy copy nix:${config.oci.internal.OCIs.${name}} oci:image:latest
                  skopeo inspect --config oci:image:latest > config.json
                  jq -e --arg arch ${if system == "x86_64-linux" then "amd64" else "arm64"} \
                    --arg entrypoint ${lib.escapeShellArg (builtins.head config.oci.containers.${name}.entrypoint)} \
                    --arg cert 'SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt' \
                    '.os == "linux" and .architecture == $arch and .config.User == "root" and
                     .config.Entrypoint == [$entrypoint] and (.config.Env | index($cert) != null)' config.json
                  umoci unpack --rootless --image image:latest bundle
                  test -x bundle/rootfs${binaries.${name}}/bin/${binaries.${name}.meta.mainProgram}
                  test -s bundle/rootfs${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt
                  touch "$out"
                ''
            )
            // {
              helm-chart = config.packages.helm-chart;
              local-build =
                pkgs.runCommand "check-local-build"
                  {
                    nativeBuildInputs = [
                      pkgs.bash
                      pkgs.python3
                    ];
                  }
                  ''
                    python ${./tests/check-local-build.py} ${./scripts/remote-build.sh}
                    touch "$out"
                  '';
            }
          );
        };
    };
}
