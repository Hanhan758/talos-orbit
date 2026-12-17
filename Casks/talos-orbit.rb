cask "talos-orbit" do
  version "2.4.0"
  sha256 "4b581760b33251b91902f1fc1c3df3d1357cfe1ba2b5b95be258deea02817552"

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
