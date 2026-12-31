import com.android.build.api.variant.ApplicationVariant
import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.roborazzi)
}

// The Rust workspace is the repository root, one level up.
val repoRoot: File = rootDir.parentFile

// Android builds use their own target directory: the desktop shell builds
// with a different rustc, and sharing `target/` would serialise the two on
// Cargo's lock and rebuild each other's artefacts.
val cargoTargetDir: File = System.getenv("METIS_ANDROID_TARGET_DIR")?.let(::File) ?: File(repoRoot, "target-android")

/** The Android app version (override with `-Pmetis.version=1.2.3`). */
val metisVersion: String = (findProperty("metis.version") as String?)?.removePrefix("v") ?: "0.0.2-rc.2"

/** 1.2.3 → 1002003; anything else (dev builds like 0.0.0-dev+sha) → 1. */
val metisVersionCode: Int = Regex("^(\\d+)\\.(\\d+)\\.(\\d+)").find(metisVersion)
    ?.destructured?.let { (a, b, c) -> a.toInt() * 1_000_000 + b.toInt() * 1_000 + c.toInt() }
    ?.takeIf { it > 0 } ?: 1

/** rustls-platform-verifier's Android component must match the crate in Cargo.lock. */
val rustlsVerifierVersion: String = File(repoRoot, "Cargo.lock").readLines().let { lines ->
    val i = lines.indexOfFirst { it.trim() == "name = \"rustls-platform-verifier-android\"" }
    lines.getOrNull(i + 1)?.substringAfter('"')?.substringBefore('"')
        ?: throw GradleException("rustls-platform-verifier-android not found in Cargo.lock")
}

/** Build the in-process Midnight prover in (`-Pmetis.native=false` to leave it out). */
val rustFeatures: List<String> = if ((findProperty("metis.native") as String?) == "false") emptyList() else listOf("native")

/** ABIs to build the Rust core for: `-Pmetis.abis=arm64-v8a,x86_64`. */
val rustAbis: List<String> = (findProperty("metis.abis") as String? ?: "arm64-v8a,x86_64")
    .split(',').map { it.trim() }.filter { it.isNotEmpty() }

android {
    namespace = "network.midnight.metis"
    compileSdk { version = release(37) { minorApiLevel = 1 } }

    defaultConfig {
        applicationId = "network.midnight.metis"
        minSdk = 28
        targetSdk = 36
        versionCode = metisVersionCode
        versionName = metisVersion
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += rustAbis }
    }

    signingConfigs {
        val store = System.getenv("METIS_KEYSTORE")
        if (store != null) {
            create("release") {
                storeFile = file(store)
                storePassword = System.getenv("METIS_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("METIS_KEY_ALIAS") ?: "metis"
                keyPassword = System.getenv("METIS_KEY_PASSWORD") ?: System.getenv("METIS_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Signed with the debug key unless a release key is configured
            // (METIS_KEYSTORE / METIS_KEYSTORE_PASSWORD / METIS_KEY_ALIAS).
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }

    buildFeatures { compose = true }

    // openFd needs the stake keys stored uncompressed.
    androidResources { noCompress += "prover" }

    packaging {
        resources.excludes += "/META-INF/{AL2.0,LGPL2.1}"
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        // Robolectric renders the golden screenshot tests with the app's resources.
        unitTests.isIncludeAndroidResources = true
    }
}

/** `cargo ndk` build of `metis-ffi` into a jniLibs-shaped directory. */
abstract class CargoNdkTask @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val release: Property<Boolean>
    @get:Input abstract val features: ListProperty<String>
    @get:Input abstract val appVersion: Property<String>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val targetDir: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        out.mkdirs()
        val args = mutableListOf("ndk", "--platform", "28")
        abis.get().forEach { args += listOf("-t", it) }
        args += listOf("-o", out.absolutePath, "build", "-p", "metis-ffi", "--locked")
        if (features.get().isNotEmpty()) args += listOf("--features", features.get().joinToString(","))
        if (release.get()) args += "--release"
        exec.exec {
            workingDir = workspace.get().asFile
            executable = "cargo"
            args(args)
            environment("CARGO_TARGET_DIR", targetDir.get().asFile.absolutePath)
            environment("METIS_VERSION", appVersion.get())
            // Debug builds without debuginfo (with it the library is ~300 MB),
            // and optimised: the key derivation and proofs are far too slow
            // unoptimised on a phone.
            environment("CARGO_PROFILE_DEV_DEBUG", "0")
            environment("CARGO_PROFILE_DEV_OPT_LEVEL", "2")
        }
    }
}

/** Kotlin bindings for `metis-ffi`, generated from a host build of it. */
abstract class UniffiBindgenTask @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val targetDir: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        val root = workspace.get().asFile
        val out = outputDir.get().asFile
        out.deleteRecursively()
        out.mkdirs()
        val target = targetDir.get().asFile
        exec.exec {
            workingDir = root
            executable = "cargo"
            args("build", "-p", "metis-ffi", "--locked")
            environment("CARGO_TARGET_DIR", target.absolutePath)
            environment("CARGO_PROFILE_DEV_DEBUG", "0")
        }
        val lib = listOf("libmetis_ffi.so", "libmetis_ffi.dylib", "metis_ffi.dll")
            .map { File(target, "debug/$it") }
            .firstOrNull { it.exists() }
            ?: throw GradleException("host build of metis-ffi not found in $target/debug")
        exec.exec {
            workingDir = root
            executable = "cargo"
            environment("CARGO_TARGET_DIR", target.absolutePath)
            environment("CARGO_PROFILE_DEV_DEBUG", "0")
            args(
                "run", "-p", "metis-ffi", "--features", "bindgen", "--bin", "uniffi-bindgen", "--locked", "--",
                "generate", "--library", lib.absolutePath, "--language", "kotlin",
                "--no-format", "--out-dir", out.absolutePath,
            )
        }
    }
}

val rustSources = fileTree(repoRoot) {
    include("Cargo.toml", "Cargo.lock", "crates/**/*.rs", "crates/**/Cargo.toml", "crates/**/build.rs")
    include("crates/**/fixtures/**", "vendor/**")
    exclude("**/target/**", "target-android/**")
}

val uniffiBindings = tasks.register<UniffiBindgenTask>("uniffiBindings") {
    workspace.set(repoRoot)
    targetDir.set(cargoTargetDir)
    sources.from(rustSources)
    outputDir.set(layout.buildDirectory.dir("generated/uniffi/kotlin"))
}

/** IBM Plex Sans from the shared `assets/fonts/`, renamed to resource names. */
abstract class FontsTask : DefaultTask() {
    @get:InputDirectory @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val fontsDir: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun copy() {
        val out = outputDir.get().asFile.resolve("font")
        out.deleteRecursively()
        out.mkdirs()
        fontsDir.get().asFile.listFiles { f -> f.name.startsWith("IBMPlexSans-") && f.extension == "otf" }!!
            .forEach { f ->
                val weight = f.nameWithoutExtension.removePrefix("IBMPlexSans-").lowercase()
                f.copyTo(out.resolve("ibm_plex_sans_$weight.otf"), overwrite = true)
            }
    }
}

val fonts = tasks.register<FontsTask>("metisFonts") {
    fontsDir.set(File(repoRoot, "assets/fonts"))
    outputDir.set(layout.buildDirectory.dir("generated/fonts/res"))
}

/**
 * Stake prover keys (`midnight/stake/build.sh`, not committed) packed into
 * debug builds when they exist, so stakes work on a test phone; the app checks
 * them against the pinned hashes. Release builds leave them out: stakes are
 * still a developer feature, as on the desktop.
 */
abstract class StakeKeysTask : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val keys: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun copy() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        keys.files.forEach { f ->
            val variant = f.parentFile.parentFile.name
            f.copyTo(out.resolve("stake-keys/$variant/${f.name}"), overwrite = true)
        }
    }
}

val stakeKeys = tasks.register<StakeKeysTask>("metisStakeKeys") {
    keys.from(fileTree(File(repoRoot, "midnight/stake/managed")) { include("*/keys/*.prover") })
    outputDir.set(layout.buildDirectory.dir("generated/stake-keys/assets"))
}

androidComponents {
    onVariants { variant: ApplicationVariant ->
        if (variant.buildType == "debug") {
            variant.sources.assets?.addGeneratedSourceDirectory(stakeKeys, StakeKeysTask::outputDir)
        }
        variant.sources.res?.addGeneratedSourceDirectory(fonts, FontsTask::outputDir)
        val name = variant.name.replaceFirstChar { it.uppercase() }
        val cargo = tasks.register<CargoNdkTask>("cargoNdk$name") {
            abis.set(rustAbis)
            release.set(variant.buildType == "release")
            features.set(rustFeatures)
            appVersion.set(metisVersion)
            workspace.set(repoRoot)
            targetDir.set(cargoTargetDir)
            sources.from(rustSources)
            outputDir.set(layout.buildDirectory.dir("generated/rust/${variant.name}/jniLibs"))
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargo, CargoNdkTask::outputDir)
        variant.sources.kotlin?.addGeneratedSourceDirectory(uniffiBindings, UniffiBindgenTask::outputDir)
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.work.runtime)
    implementation(libs.androidx.documentfile)
    implementation(libs.androidx.glance.appwidget)
    implementation(libs.androidx.glance.material3)
    implementation(libs.reorderable)
    implementation(libs.compose.material3.adaptive.layout)
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    implementation(libs.compose.material3.adaptive.navigation.suite)
    implementation(libs.compose.material.icons.extended)
    implementation(libs.kotlinx.coroutines.android)
    // Must be the version of rustls-platform-verifier-android in Cargo.lock.
    implementation("org.rustls:rustls-platform-verifier:$rustlsVerifierVersion")
    // UniFFI's Kotlin bindings call the Rust library through JNA.
    implementation("${libs.jna.get().module}:${libs.jna.get().version}@aar")

    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)

    testImplementation(libs.junit)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(libs.roborazzi.junit.rule)
    testImplementation(libs.compose.ui.test.junit4)
    testImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.rules)
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.work.testing)
}

// Golden screenshots (app/src/test/snapshots): `./gradlew recordRoborazziDebug`
// writes them, `verifyRoborazziDebug` (CI) fails when a component changes.
roborazzi {
    outputDir.set(file("src/test/snapshots"))
}
