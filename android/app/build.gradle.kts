import com.android.build.api.variant.ApplicationVariant
import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

// The Rust workspace is the repository root, one level up.
val repoRoot: File = rootDir.parentFile

// Android builds use their own target directory: the desktop shell builds
// with a different rustc, and sharing `target/` would serialise the two on
// Cargo's lock and rebuild each other's artefacts.
val cargoTargetDir: File = System.getenv("METIS_ANDROID_TARGET_DIR")?.let(::File) ?: File(repoRoot, "target-android")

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
        versionCode = 1
        versionName = (findProperty("metis.version") as String?) ?: "0.1.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += rustAbis }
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

    buildFeatures { compose = true }

    packaging {
        resources.excludes += "/META-INF/{AL2.0,LGPL2.1}"
    }

    testOptions { unitTests.isReturnDefaultValues = true }
}

/** `cargo ndk` build of `metis-ffi` into a jniLibs-shaped directory. */
abstract class CargoNdkTask @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val release: Property<Boolean>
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
        if (release.get()) args += "--release"
        exec.exec {
            workingDir = workspace.get().asFile
            executable = "cargo"
            args(args)
            environment("CARGO_TARGET_DIR", targetDir.get().asFile.absolutePath)
            // Debug builds without debuginfo: with it the library is ~300 MB.
            environment("CARGO_PROFILE_DEV_DEBUG", "0")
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

androidComponents {
    onVariants { variant: ApplicationVariant ->
        variant.sources.res?.addGeneratedSourceDirectory(fonts, FontsTask::outputDir)
        val name = variant.name.replaceFirstChar { it.uppercase() }
        val cargo = tasks.register<CargoNdkTask>("cargoNdk$name") {
            abis.set(rustAbis)
            release.set(variant.buildType == "release")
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
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    implementation(libs.compose.material3.adaptive.navigation.suite)
    implementation(libs.compose.material.icons.extended)
    implementation(libs.kotlinx.coroutines.android)
    // UniFFI's Kotlin bindings call the Rust library through JNA.
    implementation("${libs.jna.get().module}:${libs.jna.get().version}@aar")

    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)

    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.rules)
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.work.testing)
}
