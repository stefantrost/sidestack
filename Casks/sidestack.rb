cask "sidestack" do
  version "0.1.0"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/stefantrost/sidestack/releases/download/v#{version}/Sidestack-#{version}.dmg"
  name "Sidestack"
  desc "Shows where your side projects stand"
  homepage "https://github.com/stefantrost/sidestack"

  depends_on arch: :arm64
  depends_on formula: "tmux"
  depends_on macos: :ventura

  app "Sidestack.app"
  binary "#{appdir}/Sidestack.app/Contents/MacOS/sidestack"

  uninstall quit: "de.techscene.sidestack"

  zap trash: [
    "~/.config/sidestack",
    "~/Library/Application Support/sidestack",
  ]
end
