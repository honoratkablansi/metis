# UniFFI's generated bindings call into the Rust library through JNA, which
# looks classes and fields up by name.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**
-keep class uniffi.metis_ffi.** { *; }
# Called from Rust through JNI.
-keep class org.rustls.platformverifier.** { *; }
-keep class network.midnight.metis.TlsInit { *; }
