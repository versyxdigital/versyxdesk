import CoreGraphics
import CoreVideo
import Foundation
import Metal
import MetalKit
import QuartzCore
import simd
import VersyxDeskLogic

private struct UncheckedSendableBox<T>: @unchecked Sendable {
    let value: T
}

private struct QuadUniforms {
    var rect: SIMD4<Float>
    var uvRect: SIMD4<Float> = SIMD4<Float>(0, 0, 1, 1)
}

private struct YCbCrUniforms {
    var matrix: simd_float3x3
    var offset: SIMD3<Float>
    var yMaxUv: SIMD2<Float>
    var uvMaxUv: SIMD2<Float>
}

private struct PixelRect {
    var minX: Int
    var minY: Int
    var maxX: Int
    var maxY: Int

    mutating func union(x: Int, y: Int, w: Int, h: Int) {
        minX = min(minX, x)
        minY = min(minY, y)
        maxX = max(maxX, x + w)
        maxY = max(maxY, y + h)
    }

    var width: Int { max(0, maxX - minX) }
    var height: Int { max(0, maxY - minY) }
}

private final class PooledTextureSlot: @unchecked Sendable {
    let texture: MTLTexture
    var dirtyRect: PixelRect?
    private let lock = NSLock()
    private var inFlightCount: Int = 0

    init(texture: MTLTexture, dirtyRect: PixelRect? = nil) {
        self.texture = texture
        self.dirtyRect = dirtyRect
    }

    var isBusy: Bool {
        lock.lock()
        let busy = inFlightCount > 0
        lock.unlock()
        return busy
    }

    func acquireForGpu() {
        lock.lock()
        inFlightCount += 1
        lock.unlock()
    }

    func releaseFromGpu() {
        lock.lock()
        inFlightCount = max(0, inFlightCount - 1)
        lock.unlock()
    }
}

private final class WeakDisplayLinkProxy: NSObject {
    weak var target: MetalViewportRenderer?

    init(target: MetalViewportRenderer) {
        self.target = target
    }

    @MainActor
    @objc func onTick() {
        target?.displayLinkTick()
    }
}

/// Zero-copy Metal viewport renderer compositing:
/// 1. VideoToolbox NV12 `CVPixelBuffer` planes via `CVMetalTextureCache` (BT.709 / BT.601, VideoRange / FullRange).
/// 2. Triple-/quad-buffered full RGBA textures for Tile-mode Native v2, Direct RDP, and Direct VNC (`onRgbaFrame`).
/// 3. Dirty-rect-uploaded lossless LZ4 RGB444 overlay textures (`onTileOverlay`) alpha-composited crisp over video.
/// 4. Hardware remote cursor shape overlay (`0x1C` `onCursorShape`) positioned at the tracked remote cursor.
///
/// Uses an auto-pausing `CADisplayLink` (120 Hz ProMotion-aware) gated by a non-blocking 3-frame
/// in-flight semaphore so active streams run at full refresh rate with zero GPU/CPU data races
/// while idle desktops burn 0% CPU wakeups and backgrounded apps never submit GPU work.
final class MetalViewportRenderer: NSObject, MTKViewDelegate, @unchecked Sendable {
    private static let maxPoolSlots: Int = 5
    private static let idlePauseTicks: Int = 60

    let device: MTLDevice
    private let commandQueue: MTLCommandQueue
    private let nv12Pipeline: MTLRenderPipelineState
    private let rgbaOpaquePipeline: MTLRenderPipelineState
    private let rgbaBlendPipeline: MTLRenderPipelineState
    private let linearSampler: MTLSamplerState
    private let nearestSampler: MTLSamplerState
    private var textureCache: CVMetalTextureCache?

    private weak var attachedView: MTKView?
    private var displayLink: CADisplayLink?
    private var frameDrawCounter: UInt64 = 0
    private let inFlightSemaphore = DispatchSemaphore(value: 3)

    // Upload staging lock (never nested inside `stateLock`). Keeps multi-MB CPU staging and
    // `MTLTexture.replace` uploads off `stateLock` so `@MainActor draw(in:)` never stalls.
    private let uploadLock = NSLock()
    private var fullRgbaPool: [PooledTextureSlot] = []
    private var fullRgbaPoolWidth: Int = 0
    private var fullRgbaPoolHeight: Int = 0
    private var overlayPool: [PooledTextureSlot] = []
    private var overlayCpuScratch: [UInt8] = []
    private var overlayWidth: Int = 0
    private var overlayHeight: Int = 0

    // Fast render-state lock (pointer/integer swaps only).
    private let stateLock = NSLock()
    private var isDirty: Bool = true
    private var isBackgrounded: Bool = false
    private var displayLinkPaused: Bool = false
    private var idleTicks: Int = 0
    private var generation: UInt64 = 1

    private var latestPixelBuffer: CVPixelBuffer?
    private var latestFrameSeq: UInt64 = 0
    private var latestVideoSeq: UInt64 = 0
    private var latestVideoWidth: UInt32 = 0
    private var latestVideoHeight: UInt32 = 0

    // Active GPU-readable slots
    private var activeFullRgbaSlot: PooledTextureSlot?
    private var hasFullRgbaFrame: Bool = false
    private var activeOverlaySlot: PooledTextureSlot?
    private var overlayActive: Bool = false
    private var overlaySeq: UInt64 = 0

    // Remote cursor overlay (`0x1C`)
    private var cursorTexture: MTLTexture?
    private var cursorShapeId: UInt64 = 0
    private var cursorVisible: Bool = true
    private var cursorWidth: Float = 16
    private var cursorHeight: Float = 22
    private var cursorHotspotX: Float = 1
    private var cursorHotspotY: Float = 1
    private var showCursorOverlay: Bool = true
    private var cursorDesktopX: Float = 960
    private var cursorDesktopY: Float = 540

    // Active viewport layout (in UIKit points)
    private var currentLayout: ViewportLayoutModel = ViewportStateReducer.fallbackComputeLayout(
        viewportW: 390,
        viewportH: 844,
        desktopW: 1920,
        desktopH: 1080,
        scaleMode: .fit,
        zoom: 1.0,
        panX: 0,
        panY: 0,
        bottomInsetH: 0
    )
    private var preferNearest: Bool = false

    init?(device: MTLDevice? = MTLCreateSystemDefaultDevice()) {
        guard let device, let queue = device.makeCommandQueue() else {
            return nil
        }
        guard let library = device.makeDefaultLibrary()
                ?? (try? device.makeDefaultLibrary(bundle: Bundle(for: MetalViewportRenderer.self))),
              let vertexFn = library.makeFunction(name: "versyx_quad_vertex"),
              let nv12Fn = library.makeFunction(name: "versyx_nv12_fragment"),
              let rgbaFn = library.makeFunction(name: "versyx_rgba_fragment")
        else {
            return nil
        }

        do {
            let nv12Desc = MTLRenderPipelineDescriptor()
            nv12Desc.vertexFunction = vertexFn
            nv12Desc.fragmentFunction = nv12Fn
            nv12Desc.colorAttachments[0].pixelFormat = .bgra8Unorm
            self.nv12Pipeline = try device.makeRenderPipelineState(descriptor: nv12Desc)

            let opaqueDesc = MTLRenderPipelineDescriptor()
            opaqueDesc.vertexFunction = vertexFn
            opaqueDesc.fragmentFunction = rgbaFn
            opaqueDesc.colorAttachments[0].pixelFormat = .bgra8Unorm
            self.rgbaOpaquePipeline = try device.makeRenderPipelineState(descriptor: opaqueDesc)

            let blendDesc = MTLRenderPipelineDescriptor()
            blendDesc.vertexFunction = vertexFn
            blendDesc.fragmentFunction = rgbaFn
            blendDesc.colorAttachments[0].pixelFormat = .bgra8Unorm
            blendDesc.colorAttachments[0].isBlendingEnabled = true
            blendDesc.colorAttachments[0].sourceRGBBlendFactor = .sourceAlpha
            blendDesc.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
            blendDesc.colorAttachments[0].rgbBlendOperation = .add
            blendDesc.colorAttachments[0].sourceAlphaBlendFactor = .one
            blendDesc.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha
            blendDesc.colorAttachments[0].alphaBlendOperation = .add
            self.rgbaBlendPipeline = try device.makeRenderPipelineState(descriptor: blendDesc)
        } catch {
            return nil
        }

        let linearDesc = MTLSamplerDescriptor()
        linearDesc.minFilter = .linear
        linearDesc.magFilter = .linear
        linearDesc.sAddressMode = .clampToEdge
        linearDesc.tAddressMode = .clampToEdge

        let nearestDesc = MTLSamplerDescriptor()
        nearestDesc.minFilter = .nearest
        nearestDesc.magFilter = .nearest
        nearestDesc.sAddressMode = .clampToEdge
        nearestDesc.tAddressMode = .clampToEdge

        guard let linearSampler = device.makeSamplerState(descriptor: linearDesc),
              let nearestSampler = device.makeSamplerState(descriptor: nearestDesc)
        else {
            return nil
        }

        self.device = device
        self.commandQueue = queue
        self.linearSampler = linearSampler
        self.nearestSampler = nearestSampler
        super.init()

        var cache: CVMetalTextureCache?
        CVMetalTextureCacheCreate(kCFAllocatorDefault, nil, device, nil, &cache)
        self.textureCache = cache
        installDefaultArrowCursorTexture()
    }

    deinit {
        if let link = displayLink {
            if Thread.isMainThread {
                link.invalidate()
            } else {
                DispatchQueue.main.async {
                    link.invalidate()
                }
            }
        }
        if let cache = textureCache {
            CVMetalTextureCacheFlush(cache, 0)
        }
    }

    var currentGeneration: UInt64 {
        stateLock.lock()
        let g = generation
        stateLock.unlock()
        return g
    }

    @MainActor
    func attach(to view: MTKView) {
        view.device = device
        view.colorPixelFormat = .bgra8Unorm
        view.framebufferOnly = true
        view.clearColor = MTLClearColor(red: 0.0235, green: 0.0235, blue: 0.0235, alpha: 1.0) // #060606
        view.isPaused = true
        view.enableSetNeedsDisplay = false
        view.delegate = self
        attachedView = view

        displayLink?.invalidate()
        let proxy = WeakDisplayLinkProxy(target: self)
        let link = CADisplayLink(target: proxy, selector: #selector(WeakDisplayLinkProxy.onTick))
        displayLink = link
        refreshDisplayLinkRate(for: view)
        link.add(to: .main, forMode: .common)

        stateLock.lock()
        let bg = isBackgrounded
        displayLinkPaused = bg
        idleTicks = 0
        isDirty = !bg
        stateLock.unlock()
        link.isPaused = bg
    }

    @MainActor
    func refreshDisplayLinkRate(for view: MTKView) {
        guard let link = displayLink else { return }
        let screenMax = view.window?.screen.maximumFramesPerSecond ?? 60
        let maxFps = Float(min(120, max(60, screenMax)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: maxFps, preferred: maxFps)
    }

    @MainActor
    func detach() {
        displayLink?.invalidate()
        displayLink = nil
        attachedView?.delegate = nil
        attachedView = nil
    }

    @MainActor
    func flushTextureCache() {
        if let cache = textureCache {
            CVMetalTextureCacheFlush(cache, 0)
        }
    }

    /// Pauses Metal rendering and releases video/scratch buffers while the app is backgrounded
    /// so iOS never kills the process for submitting GPU command buffers in the background.
    @MainActor
    func setBackgrounded(_ paused: Bool) {
        stateLock.lock()
        isBackgrounded = paused
        generation &+= 1
        latestFrameSeq = 0
        latestVideoSeq = 0
        overlaySeq = 0
        overlayActive = false
        if paused {
            latestPixelBuffer = nil
            hasFullRgbaFrame = false
            activeFullRgbaSlot = nil
            activeOverlaySlot = nil
            isDirty = false
            displayLinkPaused = true
        } else {
            isDirty = true
            idleTicks = 0
            displayLinkPaused = false
        }
        stateLock.unlock()

        displayLink?.isPaused = paused
        if paused {
            uploadLock.lock()
            overlayCpuScratch.removeAll(keepingCapacity: false)
            overlayWidth = 0
            overlayHeight = 0
            overlayPool.removeAll(keepingCapacity: false)
            fullRgbaPool.removeAll(keepingCapacity: false)
            fullRgbaPoolWidth = 0
            fullRgbaPoolHeight = 0
            uploadLock.unlock()
            flushTextureCache()
        }
    }

    /// Advances the monotonic render generation and resets sequence tracking on reconnect,
    /// foreground return, or monitor switch so stale in-flight frames never overwrite new state.
    @discardableResult
    func advanceGeneration(clearDisplay: Bool = false) -> UInt64 {
        stateLock.lock()
        generation &+= 1
        let nextGen = generation
        latestFrameSeq = 0
        latestVideoSeq = 0
        overlaySeq = 0
        overlayActive = false
        if clearDisplay {
            latestPixelBuffer = nil
            hasFullRgbaFrame = false
            activeFullRgbaSlot = nil
            activeOverlaySlot = nil
        }
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
        return nextGen
    }

    func resetFrameOrdering() {
        _ = advanceGeneration(clearDisplay: false)
    }

    // MARK: - Producer Feeds (Safe Off Main Thread)

    func submitVideoPixelBuffer(
        _ pixelBuffer: CVPixelBuffer,
        seq: UInt64,
        width: UInt32,
        height: UInt32,
        expectedGeneration: UInt64? = nil
    ) {
        stateLock.lock()
        guard !isBackgrounded else {
            stateLock.unlock()
            return
        }
        if let expectedGeneration, expectedGeneration != generation {
            stateLock.unlock()
            return
        }
        if latestPixelBuffer != nil && seq > 0 && seq < latestVideoSeq {
            stateLock.unlock()
            return
        }
        latestPixelBuffer = pixelBuffer
        latestVideoSeq = seq
        if seq > latestFrameSeq {
            latestFrameSeq = seq
        }
        latestVideoWidth = width
        latestVideoHeight = height
        hasFullRgbaFrame = false
        // Invalidate stale lossless text-refinement overlays once a newer video frame arrives
        // (preserving an overlay with `overlaySeq > seq` that already landed for idle text polish).
        if overlaySeq < seq || seq == 0 {
            overlayActive = false
        }
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    func submitRgbaFrame(_ frame: RgbaFrameModel) {
        let w = Int(frame.width)
        let h = Int(frame.height)
        guard w > 0, h > 0, frame.rgba.count >= w * h * 4 else { return }

        stateLock.lock()
        let bg = isBackgrounded
        let activeGen = generation
        let currentActiveSlot = activeFullRgbaSlot
        stateLock.unlock()
        guard !bg else { return }

        uploadLock.lock()
        if fullRgbaPoolWidth != w || fullRgbaPoolHeight != h {
            fullRgbaPool.removeAll(keepingCapacity: true)
            fullRgbaPoolWidth = w
            fullRgbaPoolHeight = h
        }
        guard let slot = acquireUploadSlot(
            pool: &fullRgbaPool,
            activeSlot: currentActiveSlot,
            width: w,
            height: h
        ) else {
            uploadLock.unlock()
            return
        }

        frame.rgba.withUnsafeBytes { raw in
            if let ptr = raw.baseAddress {
                slot.texture.replace(
                    region: MTLRegionMake2D(0, 0, w, h),
                    mipmapLevel: 0,
                    withBytes: ptr,
                    bytesPerRow: w * 4
                )
            }
        }
        uploadLock.unlock()

        stateLock.lock()
        guard !isBackgrounded, generation == activeGen else {
            stateLock.unlock()
            return
        }
        if frame.seq > 0 && frame.seq < latestFrameSeq {
            stateLock.unlock()
            return
        }
        if frame.seq > latestFrameSeq {
            latestFrameSeq = frame.seq
        }
        activeFullRgbaSlot = slot
        hasFullRgbaFrame = true
        latestPixelBuffer = nil
        overlayActive = false
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    func submitTileOverlay(_ overlay: TileOverlayModel) {
        let w = Int(overlay.frameWidth)
        let h = Int(overlay.frameHeight)
        guard w > 0, h > 0 else { return }

        stateLock.lock()
        let bg = isBackgrounded
        let activeGen = generation
        let wasOverlayActive = overlayActive
        let currentActiveSlot = activeOverlaySlot
        stateLock.unlock()
        guard !bg else { return }

        uploadLock.lock()
        let fullRect = PixelRect(minX: 0, minY: 0, maxX: w, maxY: h)
        let needsResize = (overlayWidth != w || overlayHeight != h || overlayCpuScratch.count != w * h * 4)
        var frameDirtyRect: PixelRect?

        if needsResize {
            overlayWidth = w
            overlayHeight = h
            overlayCpuScratch = [UInt8](repeating: 0, count: w * h * 4)
            overlayPool.removeAll(keepingCapacity: true)
            frameDirtyRect = fullRect
        } else if overlay.isFullFrame || !wasOverlayActive {
            // Clear transparent overlay buffer before applying a fresh lossless text-refinement pass.
            overlayCpuScratch.withUnsafeMutableBytes { buf in
                if let ptr = buf.baseAddress {
                    memset(ptr, 0, buf.count)
                }
            }
            frameDirtyRect = fullRect
        }

        // Only apply scroll/move rects when `overlayCpuScratch` holds active previous pixels.
        if !overlay.moves.isEmpty && !overlay.isFullFrame && wasOverlayActive && !needsResize {
            let snapshot = overlayCpuScratch
            let rowBytes = w * 4
            for move in overlay.moves {
                let mw = Int(move.width)
                let mh = Int(move.height)
                let sx = Int(move.srcX)
                let sy = Int(move.srcY)
                let dx = Int(move.dstX)
                let dy = Int(move.dstY)
                guard mw > 0, mh > 0,
                      sx >= 0, sy >= 0, dx >= 0, dy >= 0,
                      sx + mw <= w, sy + mh <= h,
                      dx + mw <= w, dy + mh <= h
                else { continue }

                for row in 0..<mh {
                    let srcOff = (sy + row) * rowBytes + sx * 4
                    let dstOff = (dy + row) * rowBytes + dx * 4
                    overlayCpuScratch[dstOff..<(dstOff + mw * 4)] = snapshot[srcOff..<(srcOff + mw * 4)]
                }
                if frameDirtyRect == nil {
                    frameDirtyRect = PixelRect(minX: dx, minY: dy, maxX: dx + mw, maxY: dy + mh)
                } else {
                    frameDirtyRect?.union(x: dx, y: dy, w: mw, h: mh)
                }
            }
        }

        let rowBytes = w * 4
        for tile in overlay.tiles {
            let tx = Int(tile.x)
            let ty = Int(tile.y)
            let tw = Int(tile.width)
            let th = Int(tile.height)
            guard tw > 0, th > 0,
                  tx >= 0, ty >= 0,
                  tx + tw <= w, ty + th <= h,
                  tile.rgba.count >= tw * th * 4
            else { continue }

            tile.rgba.withUnsafeBytes { raw in
                guard let srcBase = raw.bindMemory(to: UInt8.self).baseAddress else { return }
                overlayCpuScratch.withUnsafeMutableBytes { dstRaw in
                    guard let dstBase = dstRaw.bindMemory(to: UInt8.self).baseAddress else { return }
                    let tileRowBytes = tw * 4
                    for row in 0..<th {
                        let dstPtr = dstBase.advanced(by: (ty + row) * rowBytes + tx * 4)
                        let srcPtr = srcBase.advanced(by: row * tileRowBytes)
                        memcpy(dstPtr, srcPtr, tileRowBytes)
                        // Guarantee alpha = 255 for patched lossless RGB444 pixels.
                        for px in 0..<tw {
                            dstPtr[px * 4 + 3] = 255
                        }
                    }
                }
            }
            if frameDirtyRect == nil {
                frameDirtyRect = PixelRect(minX: tx, minY: ty, maxX: tx + tw, maxY: ty + th)
            } else {
                frameDirtyRect?.union(x: tx, y: ty, w: tw, h: th)
            }
        }

        // Propagate the new dirty region into every pooled slot so whichever free slot we pick
        // uploads only the union of changes since its last upload.
        if let dirty = frameDirtyRect {
            for slot in overlayPool {
                if slot.dirtyRect == nil {
                    slot.dirtyRect = dirty
                } else {
                    slot.dirtyRect?.union(x: dirty.minX, y: dirty.minY, w: dirty.width, h: dirty.height)
                }
            }
        }

        guard let slot = acquireUploadSlot(
            pool: &overlayPool,
            activeSlot: currentActiveSlot,
            width: w,
            height: h,
            initialDirtyRect: fullRect
        ) else {
            uploadLock.unlock()
            return
        }

        if let uploadRect = slot.dirtyRect, uploadRect.width > 0, uploadRect.height > 0 {
            let ux = max(0, min(w - 1, uploadRect.minX))
            let uy = max(0, min(h - 1, uploadRect.minY))
            let uw = max(1, min(w - ux, uploadRect.maxX - ux))
            let uh = max(1, min(h - uy, uploadRect.maxY - uy))
            overlayCpuScratch.withUnsafeBytes { raw in
                if let base = raw.baseAddress {
                    let offsetPtr = base.advanced(by: uy * rowBytes + ux * 4)
                    slot.texture.replace(
                        region: MTLRegionMake2D(ux, uy, uw, uh),
                        mipmapLevel: 0,
                        withBytes: offsetPtr,
                        bytesPerRow: rowBytes
                    )
                }
            }
            slot.dirtyRect = nil
        }
        uploadLock.unlock()

        stateLock.lock()
        guard !isBackgrounded, generation == activeGen else {
            stateLock.unlock()
            return
        }
        if overlay.seq > 0 && latestVideoSeq > 0 && overlay.seq < latestVideoSeq {
            stateLock.unlock()
            return
        }
        activeOverlaySlot = slot
        overlaySeq = overlay.seq
        if overlay.seq > latestFrameSeq {
            latestFrameSeq = overlay.seq
        }
        overlayActive = true
        if overlay.isFullFrame {
            latestPixelBuffer = nil
            hasFullRgbaFrame = false
        }
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    func updateCursorShape(_ shape: CursorShapeModel) {
        let w = Int(shape.width)
        let h = Int(shape.height)

        stateLock.lock()
        cursorVisible = shape.visible && shape.standardKind != "hidden"
        if shape.shapeId == cursorShapeId {
            let shouldWake = markDirtyLocked()
            stateLock.unlock()
            if shouldWake { wakeDisplayLinkAsync() }
            return
        }
        stateLock.unlock()

        var createdCursorTex: MTLTexture?
        if let rgba = shape.rgba, w > 0, h > 0, rgba.count >= w * h * 4,
           let created = makeSharedRgbaTexture(width: w, height: h) {
            rgba.withUnsafeBytes { raw in
                if let ptr = raw.baseAddress {
                    created.replace(
                        region: MTLRegionMake2D(0, 0, w, h),
                        mipmapLevel: 0,
                        withBytes: ptr,
                        bytesPerRow: w * 4
                    )
                }
            }
            createdCursorTex = created
        }

        stateLock.lock()
        cursorShapeId = shape.shapeId
        if let createdCursorTex {
            cursorTexture = createdCursorTex
            cursorWidth = Float(w)
            cursorHeight = Float(h)
            cursorHotspotX = Float(shape.hotspotX)
            cursorHotspotY = Float(shape.hotspotY)
        } else {
            installDefaultArrowCursorTextureLocked()
        }
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    func updateViewport(layout: ViewportLayoutModel, preferNearest: Bool) {
        stateLock.lock()
        currentLayout = layout
        self.preferNearest = preferNearest
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    func updateCursorPosition(desktopX: Int32, desktopY: Int32, visible: Bool) {
        stateLock.lock()
        cursorDesktopX = Float(desktopX)
        cursorDesktopY = Float(desktopY)
        showCursorOverlay = visible
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { wakeDisplayLinkAsync() }
    }

    // MARK: - DisplayLink & MTKViewDelegate

    private func markDirtyLocked() -> Bool {
        isDirty = true
        idleTicks = 0
        if displayLinkPaused && !isBackgrounded {
            displayLinkPaused = false
            return true
        }
        return false
    }

    private func wakeDisplayLinkAsync() {
        if Thread.isMainThread {
            MainActor.assumeIsolated {
                self.resumeDisplayLinkOnMain()
            }
        } else {
            DispatchQueue.main.async { [weak self] in
                MainActor.assumeIsolated {
                    self?.resumeDisplayLinkOnMain()
                }
            }
        }
    }

    @MainActor
    private func resumeDisplayLinkOnMain() {
        stateLock.lock()
        let bg = isBackgrounded
        stateLock.unlock()
        if !bg {
            displayLink?.isPaused = false
        }
    }

    @MainActor
    fileprivate func displayLinkTick() {
        stateLock.lock()
        if isBackgrounded {
            displayLinkPaused = true
            stateLock.unlock()
            displayLink?.isPaused = true
            return
        }
        if isDirty {
            isDirty = false
            idleTicks = 0
            stateLock.unlock()
            attachedView?.draw()
            return
        }
        idleTicks += 1
        if idleTicks >= Self.idlePauseTicks {
            displayLinkPaused = true
            stateLock.unlock()
            displayLink?.isPaused = true
            return
        }
        stateLock.unlock()
    }

    @MainActor
    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {
        stateLock.lock()
        let shouldWake = markDirtyLocked()
        stateLock.unlock()
        if shouldWake { resumeDisplayLinkOnMain() }
    }

    @MainActor
    func draw(in view: MTKView) {
        stateLock.lock()
        if isBackgrounded {
            stateLock.unlock()
            return
        }
        stateLock.unlock()

        // Non-blocking 3-frame in-flight pacing so GPU backpressure never blocks @MainActor.
        guard inFlightSemaphore.wait(timeout: .now()) == .success else {
            stateLock.lock()
            let shouldWake = markDirtyLocked()
            stateLock.unlock()
            if shouldWake { resumeDisplayLinkOnMain() }
            return
        }

        guard let drawable = view.currentDrawable,
              let passDesc = view.currentRenderPassDescriptor,
              let cmdBuffer = commandQueue.makeCommandBuffer(),
              let encoder = cmdBuffer.makeRenderCommandEncoder(descriptor: passDesc)
        else {
            inFlightSemaphore.signal()
            stateLock.lock()
            let shouldWake = markDirtyLocked()
            stateLock.unlock()
            if shouldWake { resumeDisplayLinkOnMain() }
            return
        }

        stateLock.lock()
        let pixelBuffer = latestPixelBuffer
        let activeVideoW = Int(latestVideoWidth)
        let activeVideoH = Int(latestVideoHeight)
        let fullRgbaSlot = hasFullRgbaFrame ? activeFullRgbaSlot : nil
        let overlaySlot = overlayActive ? activeOverlaySlot : nil
        let cursorTex = (showCursorOverlay && cursorVisible) ? cursorTexture : nil
        let layout = currentLayout
        let ySampler = preferNearest ? nearestSampler : linearSampler
        let curX = cursorDesktopX
        let curY = cursorDesktopY
        let curW = cursorWidth
        let curH = cursorHeight
        let hotX = cursorHotspotX
        let hotY = cursorHotspotY
        stateLock.unlock()

        fullRgbaSlot?.acquireForGpu()
        overlaySlot?.acquireForGpu()

        let vw = max(1.0, layout.viewportW)
        let vh = max(1.0, layout.viewportH)
        let desktopRect = SIMD4<Float>(
            layout.offsetX / vw,
            layout.offsetY / vh,
            layout.renderedW / vw,
            layout.renderedH / vh
        )
        var desktopQuad = QuadUniforms(rect: desktopRect)

        var yMetalTexRef: CVMetalTexture?
        var uvMetalTexRef: CVMetalTexture?

        if let pixelBuffer, let cache = textureCache {
            let yW = CVPixelBufferGetWidthOfPlane(pixelBuffer, 0)
            let yH = CVPixelBufferGetHeightOfPlane(pixelBuffer, 0)
            let uvW = CVPixelBufferGetWidthOfPlane(pixelBuffer, 1)
            let uvH = CVPixelBufferGetHeightOfPlane(pixelBuffer, 1)

            let yRes = CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault,
                cache,
                pixelBuffer,
                nil,
                .r8Unorm,
                yW,
                yH,
                0,
                &yMetalTexRef
            )
            let uvRes = CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault,
                cache,
                pixelBuffer,
                nil,
                .rg8Unorm,
                uvW,
                uvH,
                1,
                &uvMetalTexRef
            )

            if yRes == kCVReturnSuccess,
               uvRes == kCVReturnSuccess,
               let yRef = yMetalTexRef,
               let uvRef = uvMetalTexRef,
               let yTex = CVMetalTextureGetTexture(yRef),
               let uvTex = CVMetalTextureGetTexture(uvRef) {
                let cleanW = (activeVideoW > 0 && activeVideoW <= yW) ? activeVideoW : yW
                let cleanH = (activeVideoH > 0 && activeVideoH <= yH) ? activeVideoH : yH
                let uvMaxX: Float = (yW > 0 && cleanW < yW) ? Float(cleanW) / Float(yW) : 1.0
                let uvMaxY: Float = (yH > 0 && cleanH < yH) ? Float(cleanH) / Float(yH) : 1.0
                let yClampMax = SIMD2<Float>(
                    yW > 0 ? max(0.0, Float(cleanW) - 0.5) / Float(yW) : 1.0,
                    yH > 0 ? max(0.0, Float(cleanH) - 0.5) / Float(yH) : 1.0
                )
                let cleanUvW = max(1.0, Float(cleanW) * 0.5)
                let cleanUvH = max(1.0, Float(cleanH) * 0.5)
                let uvClampMax = SIMD2<Float>(
                    uvW > 0 ? max(0.0, cleanUvW - 0.5) / Float(uvW) : 1.0,
                    uvH > 0 ? max(0.0, cleanUvH - 0.5) / Float(uvH) : 1.0
                )

                var videoQuad = QuadUniforms(
                    rect: desktopRect,
                    uvRect: SIMD4<Float>(0, 0, uvMaxX, uvMaxY)
                )
                var colorUniforms = Self.yCbCrUniforms(
                    for: pixelBuffer,
                    yMaxUv: yClampMax,
                    uvMaxUv: uvClampMax
                )
                encoder.setRenderPipelineState(nv12Pipeline)
                encoder.setVertexBytes(&videoQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
                encoder.setFragmentTexture(yTex, index: 0)
                encoder.setFragmentTexture(uvTex, index: 1)
                encoder.setFragmentSamplerState(ySampler, index: 0)
                encoder.setFragmentSamplerState(linearSampler, index: 1)
                encoder.setFragmentBytes(&colorUniforms, length: MemoryLayout<YCbCrUniforms>.stride, index: 0)
                encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            }
        } else if let fullRgba = fullRgbaSlot?.texture {
            encoder.setRenderPipelineState(rgbaOpaquePipeline)
            encoder.setVertexBytes(&desktopQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
            encoder.setFragmentTexture(fullRgba, index: 0)
            encoder.setFragmentSamplerState(ySampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // Composite lossless LZ4 text-refinement tiles directly over NV12 video.
        if let overlay = overlaySlot?.texture {
            encoder.setRenderPipelineState(rgbaBlendPipeline)
            encoder.setVertexBytes(&desktopQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
            encoder.setFragmentTexture(overlay, index: 0)
            encoder.setFragmentSamplerState(ySampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // Render hardware remote cursor shape (`0x1C`) directly in the Metal pass with uniform scale.
        if let cursorTex {
            let maxCursorDim = max(1.0, max(curW, curH))
            let cursorScale = max(0.5, max(layout.effectiveScale, 14.0 / maxCursorDim))
            let renderCurW = curW * cursorScale
            let renderCurH = curH * cursorScale
            let pxX = layout.offsetX + curX * layout.effectiveScale - hotX * cursorScale
            let pxY = layout.offsetY + curY * layout.effectiveScale - hotY * cursorScale
            var cursorQuad = QuadUniforms(
                rect: SIMD4<Float>(pxX / vw, pxY / vh, renderCurW / vw, renderCurH / vh)
            )
            encoder.setRenderPipelineState(rgbaBlendPipeline)
            encoder.setVertexBytes(&cursorQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
            encoder.setFragmentTexture(cursorTex, index: 0)
            encoder.setFragmentSamplerState(linearSampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        encoder.endEncoding()

        // Keep zero-copy CVMetalTexture wrappers & pooled textures alive until GPU execution finishes.
        let retainedY = UncheckedSendableBox(value: yMetalTexRef)
        let retainedUV = UncheckedSendableBox(value: uvMetalTexRef)
        let hadCvTextures = (yMetalTexRef != nil || uvMetalTexRef != nil)
        let sem = inFlightSemaphore
        cmdBuffer.addCompletedHandler { _ in
            _ = retainedY.value
            _ = retainedUV.value
            fullRgbaSlot?.releaseFromGpu()
            overlaySlot?.releaseFromGpu()
            sem.signal()
        }
        cmdBuffer.present(drawable)
        cmdBuffer.commit()

        // Flush CVMetalTextureCache strictly on @MainActor (CVMetalTextureCache is not thread-safe).
        if hadCvTextures {
            frameDrawCounter &+= 1
            if frameDrawCounter % 120 == 0, let cache = textureCache {
                CVMetalTextureCacheFlush(cache, 0)
            }
        }
    }

    // MARK: - Helpers

    private func acquireUploadSlot(
        pool: inout [PooledTextureSlot],
        activeSlot: PooledTextureSlot?,
        width: Int,
        height: Int,
        initialDirtyRect: PixelRect? = nil
    ) -> PooledTextureSlot? {
        if let free = pool.first(where: { !$0.isBusy && $0 !== activeSlot }) {
            return free
        }
        if pool.count < Self.maxPoolSlots, let tex = makeSharedRgbaTexture(width: width, height: height) {
            let slot = PooledTextureSlot(texture: tex, dirtyRect: initialDirtyRect)
            pool.append(slot)
            return slot
        }
        return nil
    }

    private func makeSharedRgbaTexture(width: Int, height: Int) -> MTLTexture? {
        let desc = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba8Unorm,
            width: width,
            height: height,
            mipmapped: false
        )
        desc.usage = [.shaderRead]
        desc.storageMode = .shared
        return device.makeTexture(descriptor: desc)
    }

    private func installDefaultArrowCursorTexture() {
        stateLock.lock()
        installDefaultArrowCursorTextureLocked()
        stateLock.unlock()
    }

    /// Synthesizes a crisp 16x22 monochrome arrow cursor with dark border as fallback when
    /// the host has not sent custom RGBA pointer bitmap pixels yet.
    private func installDefaultArrowCursorTextureLocked() {
        let w = 16
        let h = 22
        let shape: [String] = [
            "X...............",
            "XX..............",
            "XWX.............",
            "XWWX............",
            "XWWWX...........",
            "XWWWWX..........",
            "XWWWWWX.........",
            "XWWWWWWX........",
            "XWWWWWWWX.......",
            "XWWWWWWWWX......",
            "XWWWWWWWWWX.....",
            "XWWWWWWXXXXX....",
            "XWWWXWWX........",
            "XWWX.XWWX.......",
            "XWX..XWWX.......",
            "XX....XWWX......",
            "X.....XWWX......",
            ".......XX.......",
            "................",
            "................",
            "................",
            "................"
        ]
        var rgba = [UInt8](repeating: 0, count: w * h * 4)
        for (y, row) in shape.enumerated() {
            for (x, ch) in row.enumerated() {
                let off = (y * w + x) * 4
                if ch == "W" {
                    rgba[off] = 242; rgba[off + 1] = 242; rgba[off + 2] = 242; rgba[off + 3] = 255
                } else if ch == "X" {
                    rgba[off] = 10; rgba[off + 1] = 10; rgba[off + 2] = 10; rgba[off + 3] = 255
                }
            }
        }
        if let created = makeSharedRgbaTexture(width: w, height: h) {
            rgba.withUnsafeBytes { raw in
                if let ptr = raw.baseAddress {
                    created.replace(region: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0, withBytes: ptr, bytesPerRow: w * 4)
                }
            }
            cursorTexture = created
            cursorWidth = Float(w)
            cursorHeight = Float(h)
            cursorHotspotX = 1
            cursorHotspotY = 1
        }
    }

    private static func yCbCrUniforms(
        for pixelBuffer: CVPixelBuffer,
        yMaxUv: SIMD2<Float>,
        uvMaxUv: SIMD2<Float>
    ) -> YCbCrUniforms {
        let format = CVPixelBufferGetPixelFormatType(pixelBuffer)
        let isFullRange = (format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)

        var isBt601 = false
        if let attachment = CVBufferCopyAttachment(pixelBuffer, kCVImageBufferYCbCrMatrixKey, nil),
           let matrixName = attachment as? String {
            isBt601 = (matrixName == (kCVImageBufferYCbCrMatrix_ITU_R_601_4 as String))
        }

        // 8-bit neutral Cb/Cr is integer 128 -> -128.0 / 255.0 (avoids 0.5/255 green/magenta bias).
        let chromaOffset: Float = -128.0 / 255.0

        if isFullRange {
            let offset = SIMD3<Float>(0.0, chromaOffset, chromaOffset)
            if isBt601 {
                let m = simd_float3x3(
                    SIMD3<Float>(1.0, 1.0, 1.0),
                    SIMD3<Float>(0.0, -0.344136, 1.772),
                    SIMD3<Float>(1.402, -0.714136, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset, yMaxUv: yMaxUv, uvMaxUv: uvMaxUv)
            } else {
                // BT.709 Full Range
                let m = simd_float3x3(
                    SIMD3<Float>(1.0, 1.0, 1.0),
                    SIMD3<Float>(0.0, -0.187324, 1.8556),
                    SIMD3<Float>(1.5748, -0.468124, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset, yMaxUv: yMaxUv, uvMaxUv: uvMaxUv)
            }
        } else {
            // VideoRange (16..235 Y, 16..240 CbCr) — standard Windows Media Foundation NV12 output
            let offset = SIMD3<Float>(-16.0 / 255.0, chromaOffset, chromaOffset)
            if isBt601 {
                let m = simd_float3x3(
                    SIMD3<Float>(1.164384, 1.164384, 1.164384),
                    SIMD3<Float>(0.0, -0.391762, 2.017232),
                    SIMD3<Float>(1.596027, -0.812968, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset, yMaxUv: yMaxUv, uvMaxUv: uvMaxUv)
            } else {
                // BT.709 Video Range (default Windows Media Foundation H.264/HEVC)
                let m = simd_float3x3(
                    SIMD3<Float>(1.164384, 1.164384, 1.164384),
                    SIMD3<Float>(0.0, -0.213249, 2.112402),
                    SIMD3<Float>(1.792741, -0.532909, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset, yMaxUv: yMaxUv, uvMaxUv: uvMaxUv)
            }
        }
    }
}
