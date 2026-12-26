{
  description = "KubeRestic Linux development environment";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
    in
    {
      devShells.x86_64-linux.default = pkgs.mkShell {
        packages = with pkgs; [
          bash
          git
          gnumake
          rustup
          cmake
          pkg-config
          openssl
          go
          rustPlatform.bindgenHook

          cargo-deny
          cargo-shear
          mdbook
          nodejs
          treefmt
          typos

          docker-client
          kind
          kubeconform
          kubectl
          restic
        ];
      };
    };
}
