package dev.flick.android

import android.content.Context
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import android.view.WindowManager
import androidx.core.graphics.createBitmap
import java.io.ByteArrayOutputStream
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** One screenshot ready to send, plus what is needed to map points back onto the real screen. */
class CapturedScreenFrame(
    val jpegBytes: ByteArray,
    val geometry: ScreenGeometry,
)

/**
 * Mirrors the whole display into a small ImageReader for as long as Flick is
 * on, and hands out a JPEG only when the user asks something.
 *
 * Why it stays open: Android allows one VirtualDisplay per screen-sharing
 * consent, so the mirror is created once and reused for every question. Frames
 * that arrive in between are dropped immediately: nothing is kept, encoded or
 * sent unless the user is asking.
 */
class ScreenCaptureSession(
    private val context: Context,
    private val mediaProjection: MediaProjection,
    private val onScreenSharingStoppedBySystemOrUser: () -> Unit,
) {
    private val windowManager = context.getSystemService(WindowManager::class.java)
    private val captureThread = HandlerThread("flick-screen-capture").apply { start() }
    private val captureHandler = Handler(captureThread.looper)

    private val newestFrameLock = Any()
    private var newestFrameImage: Image? = null
    private var newestFrameArrivalUptimeMillis = 0L

    private var imageReader: ImageReader? = null
    private var virtualDisplay: VirtualDisplay? = null
    private var mirroredScreenshotWidth = 0
    private var mirroredScreenshotHeight = 0

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            Log.i(LOG_TAG, "Screen sharing stopped")
            onScreenSharingStoppedBySystemOrUser()
        }
    }

    fun start() {
        // Android 14+ requires the callback before the virtual display exists.
        mediaProjection.registerCallback(projectionCallback, captureHandler)
        val (screenshotWidth, screenshotHeight) = screenshotSizeForCurrentScreen()
        val newImageReader = createImageReader(screenshotWidth, screenshotHeight)
        imageReader = newImageReader
        mirroredScreenshotWidth = screenshotWidth
        mirroredScreenshotHeight = screenshotHeight
        virtualDisplay = mediaProjection.createVirtualDisplay(
            "flick-screen-mirror",
            screenshotWidth,
            screenshotHeight,
            screenshotDensityDpi(screenshotWidth),
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
            newImageReader.surface,
            null,
            captureHandler,
        )
    }

    /**
     * Returns a frame that arrived after [notBeforeUptimeMillis] (the moment
     * Flick hid its own bubble), so the screenshot shows the app underneath
     * and not Flick.
     *
     * It also waits for the screen to stop changing, because a fixed delay
     * isn't enough: when a typed question is sent, the keyboard is still
     * sliding away and would end up in the screenshot. The mirror only
     * delivers frames when something on screen changes, so "no new frame for
     * [SCREEN_QUIET_MILLIS]" means the screen has settled. Animated content
     * never settles, so this gives up after [maximumWaitMillis] and uses the
     * newest frame, even one from before [notBeforeUptimeMillis].
     */
    suspend fun captureFrame(notBeforeUptimeMillis: Long, maximumWaitMillis: Long): CapturedScreenFrame {
        resizeMirrorIfScreenRotated()

        val waitDeadline = SystemClock.uptimeMillis() + maximumWaitMillis
        while (SystemClock.uptimeMillis() < waitDeadline) {
            val (newestFrameIsFreshEnough, newestFrameArrival) = synchronized(newestFrameLock) {
                (newestFrameImage != null && newestFrameArrivalUptimeMillis >= notBeforeUptimeMillis) to
                    newestFrameArrivalUptimeMillis
            }
            val screenHasSettled = SystemClock.uptimeMillis() - newestFrameArrival >= SCREEN_QUIET_MILLIS
            if (newestFrameIsFreshEnough && screenHasSettled) break
            delay(16)
        }

        val screenBounds = windowManager.maximumWindowMetrics.bounds
        return withContext(Dispatchers.Default) {
            val screenshotBitmap = synchronized(newestFrameLock) {
                val frameImage = newestFrameImage ?: throw IllegalStateException("No screen frame yet")
                copyImageToBitmap(frameImage)
            }
            val jpegOutputStream = ByteArrayOutputStream()
            screenshotBitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, jpegOutputStream)
            CapturedScreenFrame(
                jpegBytes = jpegOutputStream.toByteArray(),
                geometry = ScreenGeometry(
                    screenshotWidth = screenshotBitmap.width,
                    screenshotHeight = screenshotBitmap.height,
                    screenWidth = screenBounds.width(),
                    screenHeight = screenBounds.height(),
                ),
            ).also { screenshotBitmap.recycle() }
        }
    }

    /**
     * A thumbnail of whatever the screen shows right now, Flick's own windows
     * included, to tell whether an action changed anything. Null before the
     * first frame. Nothing leaves the phone: it is compared and dropped.
     */
    suspend fun currentThumbnail(): ScreenThumbnail? = withContext(Dispatchers.Default) {
        val frameBitmap = synchronized(newestFrameLock) { newestFrameImage?.let(::copyImageToBitmap) }
            ?: return@withContext null
        val framePixels = IntArray(frameBitmap.width * frameBitmap.height)
        frameBitmap.getPixels(framePixels, 0, frameBitmap.width, 0, 0, frameBitmap.width, frameBitmap.height)
        ScreenThumbnail.fromArgbPixels(framePixels, frameBitmap.width, frameBitmap.height).also { frameBitmap.recycle() }
    }

    fun stop() {
        virtualDisplay?.release()
        virtualDisplay = null
        synchronized(newestFrameLock) {
            newestFrameImage?.close()
            newestFrameImage = null
        }
        imageReader?.close()
        imageReader = null
        mediaProjection.unregisterCallback(projectionCallback)
        mediaProjection.stop()
        captureThread.quitSafely()
    }

    private fun createImageReader(screenshotWidth: Int, screenshotHeight: Int): ImageReader {
        val newImageReader = ImageReader.newInstance(screenshotWidth, screenshotHeight, PixelFormat.RGBA_8888, 3)
        newImageReader.setOnImageAvailableListener({ readerWithNewFrame ->
            // Keep only the single newest frame and free the rest right away,
            // so the mirror never stalls waiting for buffers.
            val arrivedImage = try {
                readerWithNewFrame.acquireLatestImage()
            } catch (illegalStateException: IllegalStateException) {
                null
            } ?: return@setOnImageAvailableListener
            synchronized(newestFrameLock) {
                newestFrameImage?.close()
                newestFrameImage = arrivedImage
                newestFrameArrivalUptimeMillis = SystemClock.uptimeMillis()
            }
        }, captureHandler)
        return newImageReader
    }

    /** Portrait and landscape need different mirror sizes, or the screenshot comes back letterboxed. */
    private fun resizeMirrorIfScreenRotated() {
        val (screenshotWidth, screenshotHeight) = screenshotSizeForCurrentScreen()
        if (screenshotWidth == mirroredScreenshotWidth && screenshotHeight == mirroredScreenshotHeight) return
        val currentVirtualDisplay = virtualDisplay ?: return

        val replacementImageReader = createImageReader(screenshotWidth, screenshotHeight)
        currentVirtualDisplay.surface = replacementImageReader.surface
        currentVirtualDisplay.resize(screenshotWidth, screenshotHeight, screenshotDensityDpi(screenshotWidth))
        synchronized(newestFrameLock) {
            newestFrameImage?.close()
            newestFrameImage = null
        }
        imageReader?.close()
        imageReader = replacementImageReader
        mirroredScreenshotWidth = screenshotWidth
        mirroredScreenshotHeight = screenshotHeight
    }

    /** Scales the screen down so its longest side is [SCREENSHOT_LONGEST_SIDE_PIXELS]. */
    private fun screenshotSizeForCurrentScreen(): Pair<Int, Int> {
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        val screenLongestSide = max(screenBounds.width(), screenBounds.height())
        val downscaleFactor = minOf(1f, SCREENSHOT_LONGEST_SIDE_PIXELS.toFloat() / screenLongestSide)
        // Even sizes keep some GPU drivers happy.
        val screenshotWidth = ((screenBounds.width() * downscaleFactor).roundToInt() / 2) * 2
        val screenshotHeight = ((screenBounds.height() * downscaleFactor).roundToInt() / 2) * 2
        return screenshotWidth to screenshotHeight
    }

    private fun screenshotDensityDpi(screenshotWidth: Int): Int {
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        val realDensityDpi = context.resources.configuration.densityDpi
        return max(1, (realDensityDpi.toFloat() * screenshotWidth / screenBounds.width()).roundToInt())
    }

    /** RGBA rows can be padded past the image width; copy, then crop the padding off. */
    private fun copyImageToBitmap(frameImage: Image): Bitmap {
        val imagePlane = frameImage.planes[0]
        val pixelStride = imagePlane.pixelStride
        val rowPaddedWidth = imagePlane.rowStride / pixelStride
        val paddedBitmap = createBitmap(rowPaddedWidth, frameImage.height)
        val planeBuffer = imagePlane.buffer
        planeBuffer.rewind()
        paddedBitmap.copyPixelsFromBuffer(planeBuffer)
        if (rowPaddedWidth == frameImage.width) return paddedBitmap
        val croppedBitmap = Bitmap.createBitmap(paddedBitmap, 0, 0, frameImage.width, frameImage.height)
        paddedBitmap.recycle()
        return croppedBitmap
    }

    private companion object {
        const val LOG_TAG = "FlickScreen"
        const val SCREENSHOT_LONGEST_SIDE_PIXELS = 1280
        const val JPEG_QUALITY = 80
        const val SCREEN_QUIET_MILLIS = 180L
    }
}
