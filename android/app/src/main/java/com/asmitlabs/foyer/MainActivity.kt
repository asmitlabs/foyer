package com.asmitlabs.foyer

import android.Manifest
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.activity.enableEdgeToEdge

class MainActivity : ComponentActivity() {
    private val vm: Vm by viewModels()

    override fun onResume() {
        super.onResume()
        // Back from the player: show where you stopped.
        vm.refreshContinue()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Auth.init(this)
        Downloads.init(this)
        Downloads.resumeQueue(this)
        enableEdgeToEdge()
        setContent {
            val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
                Auth.handleResult(r.data) { msg -> vm.signInFinished(msg) }
            }
            val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }
            androidx.compose.runtime.LaunchedEffect(Unit) {
                if (Build.VERSION.SDK_INT >= 33) notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
            FoyerApp(vm) {
                vm.busy = true
                vm.error = ""
                launcher.launch(Auth.signInIntent())
            }
        }
    }
}
