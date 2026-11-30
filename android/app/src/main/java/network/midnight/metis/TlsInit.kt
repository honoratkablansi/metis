package network.midnight.metis

import android.content.Context

/**
 * The Midnight crates download the ZK parameters over TLS with
 * rustls-platform-verifier, which checks certificates through Android and
 * needs the app context: a plain JNI method in the same library as the
 * UniFFI bindings (`Java_network_midnight_metis_TlsInit_init`).
 */
internal object TlsInit {
    @Volatile private var done = false

    @JvmStatic private external fun init(context: Context)

    fun ensure(context: Context) {
        if (done) return
        synchronized(this) {
            if (done) return
            System.loadLibrary("metis_ffi")
            init(context.applicationContext)
            done = true
        }
    }
}
