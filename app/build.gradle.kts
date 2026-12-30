plugins {
    id("com.android.application") version "8.9.2"
    // Muse gadget protocol layer (com.altvos.muse) is Kotlin, ported from
    // echo-muse. 2.0.21 pairs with AGP 8.9.2 / Gradle 8.11.1 / JDK 17.
    id("org.jetbrains.kotlin.android") version "2.0.21"
}

dependencies {
    compileOnly("androidx.annotation:annotation:1.8.1")
    implementation("androidx.exifinterface:exifinterface:1.4.2")
    // Muse gadget connection (see NOTICE-muse-gadget.md). Bouncy Castle is
    // ~8 MB in the APK; minify/shrink stays off for now because the Rust
    // JNI surface and reflection-heavy protocol code are not yet covered by
    // keep rules — revisit with R8 once the gadget path is device-verified.
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("org.bouncycastle:bcprov-jdk18on:1.80.2")
}

val allApks = providers.gradleProperty("allApks").orNull == "true"
val androidAbis = if (!allApks) listOf("armeabi-v7a") else listOf("arm64-v8a", "armeabi-v7a", "x86", "x86_64")
val minimumAndroidApi = 25
val compileAndroidApi = 35
val androidNdkVersion = "27.3.13750724"
val rustLibraries = layout.buildDirectory.dir("generated/rustJniLibs/$allApks")

android {
    namespace = "com.altvos"
    compileSdk = compileAndroidApi
    ndkVersion = androidNdkVersion

    defaultConfig {
        applicationId = "com.altvos"
        minSdk = minimumAndroidApi
        targetSdk = 35
<<<<<<< HEAD
        versionCode = 27
        versionName = "0.8.7"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    packaging {
        resources {
            excludes += setOf(
                "META-INF/AL2.0",
                "META-INF/LGPL2.1",
                "META-INF/*.SF",
                "META-INF/*.DSA",
                "META-INF/*.RSA",
                // Multi-release JAR entries (Bouncy Castle / JSpecify)
                // collide and are unused on Android.
                "META-INF/versions/**",
            )
        }

    }

    splits {
        abi {
            isEnable = true
            reset()
            include(*androidAbis.toTypedArray())
            isUniversalApk = allApks
        }
    }

    sourceSets.named("main") {
        jniLibs.srcDir(rustLibraries)
    }

    applicationVariants.all {
        outputs.all {
            val apk = this as com.android.build.gradle.internal.api.BaseVariantOutputImpl
            val architecture = apk.getFilter(com.android.build.OutputFile.ABI) ?: "universal"
            val suffix = if (buildType.name == "release") "-unsigned" else ""
            apk.outputFileName = "altvOS-${architecture}-${versionName}-${buildType.name}${suffix}.apk"
        }
    }
}

val buildRust by tasks.registering(Exec::class) {
    workingDir = rootProject.projectDir
    inputs.files(rootProject.files("Cargo.toml", "Cargo.lock", "build.rs", "src", "ui", "vendor/i-slint-backend-android-activity", "vendor/i-slint-renderer-skia"))
    inputs.property("abis", androidAbis)
    inputs.property("api", minimumAndroidApi)
    inputs.property("compileApi", compileAndroidApi)
    inputs.property("ndk", androidNdkVersion)
    outputs.dir(rustLibraries)

    doFirst {
        val sdk = android.sdkDirectory
        val ndk = android.ndkDirectory
        environment("ANDROID_HOME", sdk.absolutePath)
        environment("ANDROID_NDK_HOME", ndk.absolutePath)
        environment("ANDROID_NDK", ndk.absolutePath)
        // cargo-ndk's ANDROID_PLATFORM is the minimum API. Slint's Java build uses the compile SDK.
        environment("ANDROID_JAR", sdk.resolve("platforms/android-${compileAndroidApi}/android.jar").absolutePath)
        // NDK 27 libc++ references strto*_l (API 26); make them weak and
        // provide local shims in lib.rs so API 25 can load the library.
        val weakSymbols = "-D__ANDROID_UNAVAILABLE_SYMBOLS_ARE_WEAK__"
        environment("CFLAGS", weakSymbols)
        environment("CXXFLAGS", weakSymbols)
    }

    val targets = androidAbis.flatMap { listOf("-t", it) }
    commandLine(
        listOf("cargo", "ndk", "--platform", minimumAndroidApi.toString()) + targets +
            listOf("-o", rustLibraries.get().asFile.absolutePath, "build", "--release", "--locked")
    )
}

tasks.named("preBuild") {
    dependsOn(buildRust)
}
