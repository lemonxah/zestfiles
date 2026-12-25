{
  lib,
  stdenv,
  rustPlatform,
  patchelf,
  desktop-file-utils,
  libGL,
  libxkbcommon,
  vulkan-loader,
  wayland,
}:

let
  root = ../..;
  runtime = [
    libGL
    libxkbcommon
    vulkan-loader
    wayland
  ];
in
rustPlatform.buildRustPackage {
  pname = "zestfiles";
  version = (lib.importTOML (root + "/Cargo.toml")).package.version;

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/assets")
      (root + "/crates")
      (root + "/data")
      (root + "/src")
      (root + "/pkg/stage.sh")
      (root + "/LICENSE")
    ];
  };

  cargoLock.lockFile = root + "/Cargo.lock";
  doCheck = false;

  nativeBuildInputs = [ patchelf ];
  buildInputs = runtime;
  nativeInstallCheckInputs = [ desktop-file-utils ];

  installPhase = ''
    runHook preInstall
    patchShebangs pkg/stage.sh
    pkg/stage.sh $out target/${stdenv.hostPlatform.rust.cargoShortTarget}/release $out
    install -Dm644 LICENSE $out/share/licenses/zestfiles/LICENSE
    install -Dm644 assets/symbols/LICENSE $out/share/licenses/zestfiles/LICENSE.symbols
    runHook postInstall
  '';

  postFixup = ''
    patchelf --add-rpath ${lib.makeLibraryPath runtime} $out/bin/zestfiles
  '';

  doInstallCheck = true;
  installCheckPhase = ''
    $out/bin/zestfiles --version
    desktop-file-validate $out/share/applications/zestfiles.desktop
  '';

  meta = {
    description = "File browser for Wayland desktops";
    homepage = "https://github.com/lemonxah/zestfiles";
    license = with lib.licenses; [
      mit
      isc
    ];
    platforms = [ "x86_64-linux" ];
    mainProgram = "zestfiles";
  };
}
