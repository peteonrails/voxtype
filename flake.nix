{
  description = "Push-to-talk voice-to-text for Linux";

  nixConfig = {
    extra-substituters = [ "https://voxtype.cachix.org" ];
    extra-trusted-public-keys = [
      "voxtype.cachix.org-1:HCgWuyuRjPY4M1bb/gVJn2FLKDxmIfrE0/C4iNbXcMc="
    ];
  };

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};

        # Separate pkgs instance for CUDA-dependent packages.
        # legacyPackages doesn't support config overrides, so consumer flakes
        # can't pass allowUnfree=true through. CUDA has a non-free license
        # (CUDA EULA) that requires this. See: https://github.com/peteonrails/voxtype/issues/135
        # Enabling CUDA globally also matches the NixOS-CUDA binary cache's
        # package set (including CUDA-sensitive dependencies like OpenVINO).
        pkgsCuda = import nixpkgs {
          inherit system;
          config = {
            allowUnfree = true;
            cudaSupport = true;
          };
        };

        voxtype = import ./nix/packages.nix {
          inherit pkgs pkgsCuda;
          src = self;
        };

      in {
        packages = voxtype.packages;

        # Development shell with all dependencies
        devShells.default = pkgs.mkShell {
          inputsFrom = [ voxtype.packages.voxtype-unwrapped ];

          LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
          packages = with pkgs; [
            rust-analyzer
            rustfmt
            clippy
          ] ++ voxtype.runtimeDeps;
        };
      }) // {
        # Home Manager module for declarative user-level configuration
        # This is the recommended way to use Voxtype on NixOS
        homeManagerModules.default = import ./nix/home-manager-module.nix;

        # NixOS module for system-level configuration
        # Provides typing backend selection, input group management, and ydotool daemon
        nixosModules.default = import ./nix/nixos-module.nix;

        # Builds the package set against the consumer's nixpkgs, so their
        # overlays and config apply instead of this flake's locked input.
        overlays.default = final: _prev: {
          voxtypePackages = (import ./nix/packages.nix {
            pkgs = final;
            src = self;
          }).packages;
        };
      };
}
