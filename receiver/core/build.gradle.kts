// Platform-independent receiver logic (RTP, jitter buffer, decoding), tested on the JVM.
plugins {
    id("org.jetbrains.kotlin.jvm")
}

kotlin {
    jvmToolchain(17)
}

dependencies {
    // Pure-Java Opus (port of libopus): no NDK, and runs in JVM unit tests.
    api("io.github.jaredmdobson:concentus:1.0.2")
    testImplementation(kotlin("test"))
}

tasks.test {
    useJUnitPlatform()
    testLogging {
        events("failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
