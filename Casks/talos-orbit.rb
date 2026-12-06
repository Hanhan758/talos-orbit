cask "talos-orbit" do
  version "2.2.1"
  sha256 "b13842be99c9efb816f9faa3fa86cf0296e3817f5d86f52dd2150c55f18376a9"

  url "https://github.com/Hanhan758/talos-orbit/releases/download/v#{version}/TALOS-Orbit-#{version}-arm64.zip",
      verified: "github.com/Hanhan758/talos-orbit/"
  name "TALOS Orbit"
  desc "AI-era native macOS manager for Apple Silicon and Agent developers"
  homepage "https://github.com/Hanhan758/talos-orbit"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :sonoma"
  depends_on arch: :arm64

  app "TALOS Orbit.app"
  binary "#{appdir}/TALOS Orbit.app/Contents/Resources/Tools/talos-orbit-engine", target: "orbit"

  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/TALOS Orbit.app"],
                   sudo: false,
                   must_succeed: false
  end

  zap trash: [
    "~/Library/Application Support/TALOS Orbit",
    "~/Library/Caches/local.talos.orbit",
    "~/Library/Preferences/local.talos.orbit.plist",
    "~/Library/WebKit/local.talos.orbit",
  ]
end
