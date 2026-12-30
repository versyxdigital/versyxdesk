import CoreVideo
import Foundation
import Metal
import MetalKit
import QuartzCore
import simd
import VersyxDeskLogic

private struct QuadUniforms {
    var rect: SIMD4<Float>
    var uvRect: SIMD4<Float> = SIMD4<Float>(0, 0, 1, 1)
}

private struct YCbCrUniforms {
    var matrix: simd_float3x3
    var offset: SIMD3<Float>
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
/// 2. Full RGBA frames for Tile-mode Native v2, Direct RDP, and Direct VNC (`onRgbaFrame`).
/// 3. Lossless LZ4 RGB444 dirty-tile overlay patches (`onTileOverlay`) alpha-composited crisp over video.
/// 4. Hardware remote cursor shape overlay (`0x1C` `onCursorShape`) positioned at the tracked remote cursor.
///
/// Uses an event-driven `CADisplayLink` dirty trigger (`mtkView.isPaused = true`) so active 60/120 FPS
/// streams render smoothly while static desktops consume near-zero GPU power.
final class MetalViewportRenderer: NSObject, MTKViewDelegate, @unchecked Sendable {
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

    // Frame state lock (holds only fast pointer/struct swaps; heavy texture uploads happen outside UI thread or cleanly bounded).
    private let stateLock = NSLock()
    private var isDirty: Bool = true
    private var latestPixelBuffer: CVPixelBuffer?
    private var latestVideoSeq: UInt64 = 0
    private var latestVideoWidth: UInt32 = 0
    private var latestVideoHeight: UInt32 = 0

    // Persistent RGBA backing (for full RGBA Tile/RDP/VNC frames)
    private var fullRgbaTexture: MTLTexture?
    private var fullRgbaSeq: UInt64 = 0
    private var hasFullRgbaFrame: Bool = false

    // Lossless LZ4 dirty-tile overlay texture (alpha=1 where patched, alpha=0 where transparent)
    private var overlayTexture: MTLTexture?
    private var overlayCpuScratch: [UInt8] = []
    private var overlayWidth: Int = 0
    private var overlayHeight: Int = 0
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
        let maxFps = Float(min(120, max(60, view.window?.screen.maximumFramesPerSecond ?? 60)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: maxFps, preferred: maxFps)
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    @MainActor
    func detach() {
        displayLink?.invalidate()
        displayLink = nil
        attachedView?.delegate = nil
        attachedView = nil
    }

    func flushTextureCache() {
        stateLock.lock()
        if let cache = textureCache {
            CVMetalTextureCacheFlush(cache, 0)
        }
        stateLock.unlock()
    }

    func resetFrameOrdering() {
        stateLock.lock()
        latestVideoSeq = 0
        overlaySeq = 0
        overlayActive = false
        isDirty = true
        stateLock.unlock()
    }

    // MARK: - Producer Feeds (Safe Off Main Thread)

    func submitVideoPixelBuffer(_ pixelBuffer: CVPixelBuffer, seq: UInt64, width: UInt32, height: UInt32) {
        stateLock.lock()
        if latestPixelBuffer != nil && seq > 0 && seq < latestVideoSeq {
            stateLock.unlock()
            return
        }
        latestPixelBuffer = pixelBuffer
        latestVideoSeq = seq
        latestVideoWidth = width
        latestVideoHeight = height
        hasFullRgbaFrame = false
        // Invalidate stale lossless text-refinement overlays once a newer video frame arrives
        // (preserving an overlay with `overlaySeq > seq` that already landed for idle text polish).
        if overlaySeq < seq || seq == 0 {
            overlayActive = false
        }
        isDirty = true
        stateLock.unlock()
    }

    func submitRgbaFrame(_ frame: RgbaFrameModel) {
        let w = Int(frame.width)
        let h = Int(frame.height)
        guard w > 0, h > 0, frame.rgba.count >= w * h * 4 else { return }

        stateLock.lock()
        let tex = ensureSharedRgbaTexture(existing: &fullRgbaTexture, width: w, height: h)
        if let tex {
            frame.rgba.withUnsafeBytes { raw in
                if let ptr = raw.baseAddress {
                    tex.replace(
                        region: MTLRegionMake2D(0, 0, w, h),
                        mipmapLevel: 0,
                        withBytes: ptr,
                        bytesPerRow: w * 4
                    )
                }
            }
            fullRgbaSeq = frame.seq
            hasFullRgbaFrame = true
            latestPixelBuffer = nil
            overlayActive = false
            isDirty = true
        }
        stateLock.unlock()
    }

    func submitTileOverlay(_ overlay: TileOverlayModel) {
        let w = Int(overlay.frameWidth)
        let h = Int(overlay.frameHeight)
        guard w > 0, h > 0 else { return }

        stateLock.lock()
        let needsResize = (overlayWidth != w || overlayHeight != h || overlayCpuScratch.count != w * h * 4)
        if needsResize {
            overlayWidth = w
            overlayHeight = h
            overlayCpuScratch = [UInt8](repeating: 0, count: w * h * 4)
            overlayTexture = nil
        } else if overlay.isFullFrame || !overlayActive {
            // Clear transparent overlay buffer before applying a fresh lossless text-refinement pass.
            overlayCpuScratch.withUnsafeMutableBytes { buf in
                if let ptr = buf.baseAddress {
                    memset(ptr, 0, buf.count)
                }
            }
        }

        // Apply scroll/move rects on CPU scratch if present.
        if !overlay.moves.isEmpty && !overlay.isFullFrame {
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
        }

        if let tex = ensureSharedRgbaTexture(existing: &overlayTexture, width: w, height: h) {
            overlayCpuScratch.withUnsafeBytes { raw in
                if let ptr = raw.baseAddress {
                    tex.replace(
                        region: MTLRegionMake2D(0, 0, w, h),
                        mipmapLevel: 0,
                        withBytes: ptr,
                        bytesPerRow: rowBytes
                    )
                }
            }
            overlaySeq = overlay.seq
            overlayActive = true
            if overlay.isFullFrame {
                latestPixelBuffer = nil
                hasFullRgbaFrame = false
            }
            isDirty = true
        }
        stateLock.unlock()
    }

    func updateCursorShape(_ shape: CursorShapeModel) {
        stateLock.lock()
        defer { stateLock.unlock() }
        cursorVisible = shape.visible && shape.standardKind != "hidden"
        guard shape.shapeId != cursorShapeId else {
            isDirty = true
            return
        }
        cursorShapeId = shape.shapeId

        let w = Int(shape.width)
        let h = Int(shape.height)
        if let rgba = shape.rgba, w > 0, h > 0, rgba.count >= w * h * 4 {
            var tex: MTLTexture? = nil
            if let created = ensureSharedRgbaTexture(existing: &tex, width: w, height: h) {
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
                cursorTexture = created
                cursorWidth = Float(w)
                cursorHeight = Float(h)
                cursorHotspotX = Float(shape.hotspotX)
                cursorHotspotY = Float(shape.hotspotY)
            }
        } else {
            installDefaultArrowCursorTexture()
        }
        isDirty = true
    }

    func updateViewport(layout: ViewportLayoutModel, preferNearest: Bool) {
        stateLock.lock()
        currentLayout = layout
        self.preferNearest = preferNearest
        isDirty = true
        stateLock.unlock()
    }

    func updateCursorPosition(desktopX: Int32, desktopY: Int32, visible: Bool) {
        stateLock.lock()
        cursorDesktopX = Float(desktopX)
        cursorDesktopY = Float(desktopY)
        showCursorOverlay = visible
        isDirty = true
        stateLock.unlock()
    }

    // MARK: - DisplayLink & MTKViewDelegate

    @MainActor
    fileprivate func displayLinkTick() {
        stateLock.lock()
        let shouldDraw = isDirty
        if shouldDraw { isDirty = false }
        stateLock.unlock()
        if shouldDraw {
            attachedView?.draw()
        }
    }

    @MainActor
    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {
        stateLock.lock()
        isDirty = true
        stateLock.unlock()
    }

    @MainActor
    func draw(in view: MTKView) {
        guard let drawable = view.currentDrawable,
              let passDesc = view.currentRenderPassDescriptor,
              let cmdBuffer = commandQueue.makeCommandBuffer(),
              let encoder = cmdBuffer.makeRenderCommandEncoder(descriptor: passDesc)
        else {
            return
        }

        stateLock.lock()
        let pixelBuffer = latestPixelBuffer
        let activeVideoW = Int(latestVideoWidth)
        let activeVideoH = Int(latestVideoHeight)
        let fullRgba = hasFullRgbaFrame ? fullRgbaTexture : nil
        let overlay = overlayActive ? overlayTexture : nil
        let cursorTex = (showCursorOverlay && cursorVisible) ? cursorTexture : nil
        let layout = currentLayout
        let sampler = preferNearest ? nearestSampler : linearSampler
        let curX = cursorDesktopX
        let curY = cursorDesktopY
        let curW = cursorWidth
        let curH = cursorHeight
        let hotX = cursorHotspotX
        let hotY = cursorHotspotY
        stateLock.unlock()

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
                // Crop UV strictly to active desktop dimensions so VideoToolbox macroblock padding
                // (e.g. 1088 vs 1080 height) is never sampled or stretched onto screen. When cropped
                // inside a padded plane, pull the max edge in by 1 luma pixel (0.5 chroma texel) so
                // linear 4:2:0 filtering never bleeds into the first zero-padded chroma row/col.
                let cleanW = (activeVideoW > 0 && activeVideoW <= yW) ? activeVideoW : yW
                let cleanH = (activeVideoH > 0 && activeVideoH <= yH) ? activeVideoH : yH
                let uvMaxX: Float = (yW > 0 && cleanW < yW) ? Float(max(1, cleanW - 1)) / Float(yW) : 1.0
                let uvMaxY: Float = (yH > 0 && cleanH < yH) ? Float(max(1, cleanH - 1)) / Float(yH) : 1.0
                var videoQuad = QuadUniforms(
                    rect: desktopRect,
                    uvRect: SIMD4<Float>(0, 0, uvMaxX, uvMaxY)
                )
                var colorUniforms = Self.yCbCrUniforms(for: pixelBuffer)
                encoder.setRenderPipelineState(nv12Pipeline)
                encoder.setVertexBytes(&videoQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
                encoder.setFragmentTexture(yTex, index: 0)
                encoder.setFragmentTexture(uvTex, index: 1)
                encoder.setFragmentSamplerState(sampler, index: 0)
                encoder.setFragmentBytes(&colorUniforms, length: MemoryLayout<YCbCrUniforms>.stride, index: 0)
                encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
            }
        } else if let fullRgba {
            encoder.setRenderPipelineState(rgbaOpaquePipeline)
            encoder.setVertexBytes(&desktopQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
            encoder.setFragmentTexture(fullRgba, index: 0)
            encoder.setFragmentSamplerState(sampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // Composite lossless LZ4 text-refinement tiles directly over NV12 video.
        if let overlay {
            encoder.setRenderPipelineState(rgbaBlendPipeline)
            encoder.setVertexBytes(&desktopQuad, length: MemoryLayout<QuadUniforms>.stride, index: 0)
            encoder.setFragmentTexture(overlay, index: 0)
            encoder.setFragmentSamplerState(sampler, index: 0)
            encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4)
        }

        // Render hardware remote cursor shape (`0x1C`) directly in the Metal pass.
        if let cursorTex {
            let scale = max(0.5, layout.effectiveScale)
            let renderCurW = max(14.0, curW * scale)
            let renderCurH = max(14.0, curH * scale)
            let pxX = layout.offsetX + curX * layout.effectiveScale - hotX * (renderCurW / max(1, curW))
            let pxY = layout.offsetY + curY * layout.effectiveScale - hotY * (renderCurH / max(1, curH))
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
        // Keep zero-copy CVMetalTexture wrappers alive until GPU command execution completes,
        // and periodically flush unused cache wrappers so VRAM stays flat across multi-hour sessions.
        let retainedY = yMetalTexRef
        let retainedUV = uvMetalTexRef
        if retainedY != nil || retainedUV != nil {
            frameDrawCounter &+= 1
            let shouldFlushCache = (frameDrawCounter % 120 == 0)
            let cacheRef = shouldFlushCache ? textureCache : nil
            cmdBuffer.addCompletedHandler { _ in
                _ = retainedY
                _ = retainedUV
                if let cacheRef {
                    CVMetalTextureCacheFlush(cacheRef, 0)
                }
            }
        }
        cmdBuffer.present(drawable)
        cmdBuffer.commit()
    }

    // MARK: - Helpers

    private func ensureSharedRgbaTexture(existing: inout MTLTexture?, width: Int, height: Int) -> MTLTexture? {
        if let current = existing, current.width == width, current.height == height {
            return current
        }
        let desc = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba8Unorm,
            width: width,
            height: height,
            mipmapped: false
        )
        desc.usage = [.shaderRead]
        desc.storageMode = .shared
        let created = device.makeTexture(descriptor: desc)
        existing = created
        return created
    }

    /// Synthesizes a crisp 16x22 monochrome arrow cursor with dark border as fallback when
    /// the host has not sent custom RGBA pointer bitmap pixels yet.
    private func installDefaultArrowCursorTexture() {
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
        var tex: MTLTexture? = nil
        if let created = ensureSharedRgbaTexture(existing: &tex, width: w, height: h) {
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

    private static func yCbCrUniforms(for pixelBuffer: CVPixelBuffer) -> YCbCrUniforms {
        let format = CVPixelBufferGetPixelFormatType(pixelBuffer)
        let isFullRange = (format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)

        var isBt601 = false
        if let attachment = CVBufferCopyAttachment(pixelBuffer, kCVImageBufferYCbCrMatrixKey, nil),
           let matrixName = attachment as? String {
            isBt601 = (matrixName == (kCVImageBufferYCbCrMatrix_ITU_R_601_4 as String))
        }

        if isFullRange {
            let offset = SIMD3<Float>(0.0, -0.5, -0.5)
            if isBt601 {
                let m = simd_float3x3(
                    SIMD3<Float>(1.0, 1.0, 1.0),
                    SIMD3<Float>(0.0, -0.344136, 1.772),
                    SIMD3<Float>(1.402, -0.714136, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset)
            } else {
                // BT.709 Full Range
                let m = simd_float3x3(
                    SIMD3<Float>(1.0, 1.0, 1.0),
                    SIMD3<Float>(0.0, -0.187324, 1.8556),
                    SIMD3<Float>(1.5748, -0.468124, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset)
            }
        } else {
            // VideoRange (16..235 Y, 16..240 CbCr) — standard Windows Media Foundation NV12 output
            let offset = SIMD3<Float>(-16.0 / 255.0, -0.5, -0.5)
            if isBt601 {
                let m = simd_float3x3(
                    SIMD3<Float>(1.164384, 1.164384, 1.164384),
                    SIMD3<Float>(0.0, -0.391762, 2.017232),
                    SIMD3<Float>(1.596027, -0.812968, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset)
            } else {
                // BT.709 Video Range (default Windows Media Foundation H.264/HEVC)
                let m = simd_float3x3(
                    SIMD3<Float>(1.164384, 1.164384, 1.164384),
                    SIMD3<Float>(0.0, -0.213249, 2.112402),
                    SIMD3<Float>(1.792741, -0.532909, 0.0)
                )
                return YCbCrUniforms(matrix: m, offset: offset)
            }
        }
    }
}
