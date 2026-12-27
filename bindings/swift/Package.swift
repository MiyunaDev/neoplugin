// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "UeeEngine",
    platforms: [
        .iOS(.v14),
        .macOS(.v12),
    ],
    products: [
        .library(
            name: "UeeEngine",
            targets: ["UeeEngine"]
        ),
    ],
    targets: [
        .target(
            name: "CUee",
            path: "Sources/CUee",
            publicHeadersPath: "include",
            linkerSettings: [
                .linkedLibrary("uee_api_ffi"),
            ]
        ),
        .target(
            name: "UeeEngine",
            dependencies: ["CUee"],
            path: "Sources/UeeEngine"
        ),
    ]
)
