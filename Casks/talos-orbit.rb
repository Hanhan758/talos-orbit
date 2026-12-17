cask "talos-orbit" do
  version "2.3.0"
  sha256 "36076d9d4627f780329c3fb534b1f3522e3eb3587609ba23111dc494ba8aab21"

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

  zap trash: [
    "~/Library/Application Support/TALOS Orbit",
    "~/Library/Caches/local.talos.orbit",
    "~/Library/Preferences/local.talos.orbit.plist",
    "~/Library/WebKit/local.talos.orbit",
  ]
end
