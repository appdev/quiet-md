import java.util.Properties

// The Android app: a thin host (QuietActivity, vendor/gpui_android's GpuiActivity) around the Rust
// library packaging/android/build-rust.sh puts in jniLibs. Version from the root Cargo.toml.
plugins { id("com.android.application") }

val cargoVersion: String = rootDir.resolve("../../Cargo.toml").readLines()
    .first { it.startsWith("version = ") }.substringAfter('"').substringBefore('"')
// 0.2.3 -> 2003; a release candidate's suffix ignored.
val versionNumber = cargoVersion.substringBefore('-').split('.').map { it.toInt() }.let { (a, b, c) -> a * 1_000_000 + b * 1_000 + c }
val localSigningFile = rootDir.resolve("signing.local.properties")
val environmentKeystore = System.getenv("QUIET_ANDROID_KEYSTORE")?.takeIf { it.isNotEmpty() }

android {
    namespace = "com.s1dashu.quietmd"
    compileSdk = 36
    ndkVersion = "27.1.12297006"
    defaultConfig {
        applicationId = "com.s1dashu.quietmd"
        minSdk = 29
        targetSdk = 36
        versionCode = versionNumber
        versionName = cargoVersion
    }
    signingConfigs {
        create("release") {
            if (environmentKeystore != null) {
                storeFile = file(environmentKeystore)
                storePassword = System.getenv("QUIET_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("QUIET_ANDROID_KEY_ALIAS") ?: "quiet"
            } else if (localSigningFile.isFile) {
                val properties = Properties().apply { localSigningFile.reader().use { load(it) } }
                fun property(name: String) = requireNotNull(properties.getProperty(name)?.takeIf { it.isNotBlank() }) {
                    "Missing $name in signing.local.properties"
                }
                storeFile = rootDir.resolve(property("storeFile"))
                storePassword = rootDir.resolve(property("passwordFile")).bufferedReader().use { it.readLine() }
                require(!storePassword.isNullOrEmpty()) { "The Android signing password file is empty" }
                keyAlias = property("keyAlias")
            }
            keyPassword = storePassword
        }
    }
    val releaseSigning = signingConfigs.getByName("release")
    buildTypes {
        debug {
            if (localSigningFile.isFile) signingConfig = releaseSigning
        }
        release {
            isMinifyEnabled = false
            if (releaseSigning.storeFile != null) signingConfig = releaseSigning
        }
    }
    sourceSets["main"].kotlin.srcDir("../../../vendor/gpui_android/android/src/main/kotlin")
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    packaging { jniLibs.useLegacyPackaging = false }
    lint { abortOnError = false; checkReleaseBuilds = false }
}

dependencies {
    // FileProvider: a document handed to another app through the share sheet.
    implementation("androidx.core:core:1.17.0")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
}
