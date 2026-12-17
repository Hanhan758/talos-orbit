// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "TalosOrbit",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "TalosOrbit", targets: ["TalosMacCare"]),
        .executable(name: "TalosAskpass", targets: ["TalosAskpass"]),
    ],
    targets: [
        .executableTarget(
            name: "TalosMacCare",
            path: "Sources/TalosMacCare"
        ),
        .executableTarget(
            name: "TalosAskpass",
            path: "Sources/TalosAskpass"
        ),
        .testTarget(name: "OrbitTests", dependencies: ["TalosMacCare"]),
    ],
    swiftLanguageModes: [.v5]
)
