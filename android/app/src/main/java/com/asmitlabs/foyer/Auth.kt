package com.asmitlabs.foyer

import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import android.util.Base64
import kotlinx.coroutines.suspendCancellableCoroutine
import net.openid.appauth.AuthState
import net.openid.appauth.AuthorizationException
import net.openid.appauth.AuthorizationRequest
import net.openid.appauth.AuthorizationResponse
import net.openid.appauth.AuthorizationService
import net.openid.appauth.AuthorizationServiceConfiguration
import net.openid.appauth.ResponseTypeValues
import org.json.JSONObject
import java.io.IOException
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

/**
 * Google sign-in (OAuth 2.0 with PKCE through the system browser).
 * The refresh token lives in this app's private storage, which other apps cannot read.
 */
object Auth {
    private const val SCOPE = "https://www.googleapis.com/auth/drive.readonly openid email"
    private lateinit var prefs: SharedPreferences
    private lateinit var service: AuthorizationService
    private var state: AuthState? = null
    var email: String = ""
        private set

    fun init(ctx: Context) {
        if (this::prefs.isInitialized) return
        prefs = ctx.applicationContext.getSharedPreferences("foyer", Context.MODE_PRIVATE)
        service = AuthorizationService(ctx.applicationContext)
        state = prefs.getString("auth", null)?.let { runCatching { AuthState.jsonDeserialize(it) }.getOrNull() }
        email = prefs.getString("email", "") ?: ""
    }

    val signedIn: Boolean get() = state?.refreshToken != null

    fun signInIntent(): Intent {
        val config = AuthorizationServiceConfiguration(
            Uri.parse("https://accounts.google.com/o/oauth2/v2/auth"),
            Uri.parse("https://oauth2.googleapis.com/token"),
        )
        val request = AuthorizationRequest.Builder(
            config,
            BuildConfig.CLIENT_ID,
            ResponseTypeValues.CODE,
            Uri.parse(BuildConfig.REDIRECT_SCHEME + ":/oauth2redirect"),
        )
            .setScope(SCOPE)
            .setPrompt(AuthorizationRequest.Prompt.CONSENT)
            .setAdditionalParameters(mapOf("access_type" to "offline"))
            .build()
        return service.getAuthorizationRequestIntent(request)
    }

    /** Finishes the sign-in. [done] gets null on success, or an error message. */
    fun handleResult(data: Intent?, done: (String?) -> Unit) {
        val response = data?.let { AuthorizationResponse.fromIntent(it) }
        val failure = data?.let { AuthorizationException.fromIntent(it) }
        if (response == null) {
            done(failure?.errorDescription ?: failure?.error ?: "Sign-in was cancelled")
            return
        }
        val st = AuthState(response, failure)
        service.performTokenRequest(response.createTokenExchangeRequest()) { tokens, ex ->
            st.update(tokens, ex)
            if (tokens == null || st.refreshToken == null) {
                done(ex?.errorDescription ?: "Google did not return a refresh token. Please try again.")
            } else {
                state = st
                email = emailFrom(tokens.idToken)
                prefs.edit().putString("auth", st.jsonSerializeString()).putString("email", email).apply()
                done(null)
            }
        }
    }

    /** A fresh access token, refreshed when needed. */
    suspend fun token(): String = suspendCancellableCoroutine { cont ->
        val st = state
        if (st == null) {
            cont.resumeWithException(IOException("Not signed in"))
            return@suspendCancellableCoroutine
        }
        st.performActionWithFreshTokens(service) { access, _, ex ->
            prefs.edit().putString("auth", st.jsonSerializeString()).apply()
            if (access != null) {
                cont.resume(access)
            } else {
                if (ex?.error == "invalid_grant") signOut()
                cont.resumeWithException(IOException(ex?.errorDescription ?: "Could not refresh the Google sign-in"))
            }
        }
    }

    /** Makes the next [token] call fetch a new access token, after Google refused the current one. */
    fun invalidate() {
        state?.needsTokenRefresh = true
    }

    fun signOut() {
        state = null
        email = ""
        prefs.edit().remove("auth").remove("email").apply()
    }

    private fun emailFrom(idToken: String?): String {
        return try {
            val payload = idToken!!.split(".")[1]
            val json = String(Base64.decode(payload, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP))
            JSONObject(json).optString("email", "")
        } catch (e: Exception) {
            ""
        }
    }
}
