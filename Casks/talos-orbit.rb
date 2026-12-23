cask "talos-orbit" do
  version "2.6.0"
  sha256 "142f9751c187958a7af5d2700b0dd96c2ad1e6cf043370a1c6156c69af3a4868"

  url "https://github.com/Hanhan758/talos-orbit/releases/download/v#{version}/TALOS-Orbit-#{version}-arm64.zip"
  name "TALOS Orbit"
  desc "AI-era native macOS manager for Apple Silicon and Agent developers"
  homepage "https://github.com/Hanhan758/talos-orbit"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: :sonoma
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
