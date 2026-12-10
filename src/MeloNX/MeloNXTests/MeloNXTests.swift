//
//  MeloNXTests.swift
//  MeloNXTests
//
//  Created by Stossy11 on 3/11/2024.
//

import Testing
@testable import MeloNX

struct MeloNXTests {

    @Test func versionComparisonUsesSemanticComponents() {
        #expect(isVersionNewer("1.10.0", than: "1.9.9"))
        #expect(isVersionNewer("2.0.0", than: "1.99.0"))
        #expect(!isVersionNewer("1.0.0", than: "1.0.0"))
        #expect(!isVersionNewer("1.9.9", than: "1.10.0"))
    }

}
