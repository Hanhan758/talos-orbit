import AppKit
import MetalKit
import SwiftUI

/// 独立的本地 Metal 视图。减弱动态效果、非活动窗口和后台均停在静帧。
struct OrbitBlackHole: View {
    let dark: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Environment(\.controlActiveState) private var windowState
    @Environment(\.scenePhase) private var scenePhase
    @State private var renderer: BlackHoleRenderer?

    var body: some View {
        Group {
            if let renderer {
                AccretionView(renderer: renderer, dark: dark,
                              paused: reduced || windowState == .inactive || scenePhase != .active)
            } else {
                // Metal 不可用时保留静态轮廓，加载编译器不阻塞主窗口。
                GeometryReader { proxy in
                    let radius = min(proxy.size.width / 8, proxy.size.height / 4.4)
                    ZStack {
                        Circle().fill(.black).frame(width: 2 * radius, height: 2 * radius)
                            .overlay(Circle().stroke(.orange.opacity(0.86), lineWidth: 2))
                            .shadow(color: .orange, radius: 14)
                        Ellipse().stroke(.orange, lineWidth: 2).frame(width: radius * 6, height: radius * 0.35)
                            .shadow(color: .orange, radius: 5)
                    }.rotationEffect(.degrees(-6)).frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .task {
            if renderer == nil {
                let result = await Task.detached(priority: .userInitiated) { BlackHoleRenderer.shared }.value
                if !Task.isCancelled { renderer = result }
            }
        }
        .allowsHitTesting(false).accessibilityHidden(true)
    }
}

private struct AccretionView: NSViewRepresentable {
    let renderer: BlackHoleRenderer
    let dark: Bool
    let paused: Bool

    final class Coordinator: NSObject, MTKViewDelegate {
        let renderer: BlackHoleRenderer
        var dark: Bool
        var hasDrawn = false
        var runningSince: TimeInterval?
        var elapsed: TimeInterval = 0

        init(renderer: BlackHoleRenderer, dark: Bool) {
            self.renderer = renderer
            self.dark = dark
        }

        func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {
            if view.isPaused { view.needsDisplay = true }
        }

        func draw(in view: MTKView) {
            guard view.drawableSize.width > 0, view.drawableSize.height > 0,
                  let drawable = view.currentDrawable else { return }
            let time = elapsed + (runningSince.map { CACurrentMediaTime() - $0 } ?? 0)
            let phase = Float(time.truncatingRemainder(dividingBy: 24))
            hasDrawn = renderer.render(to: drawable.texture, time: phase, dark: dark, presenting: drawable) != nil
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(renderer: renderer, dark: dark) }

    func makeNSView(context: Context) -> MTKView {
        let view = MTKView(frame: .zero, device: renderer.device)
        view.isPaused = true
        view.enableSetNeedsDisplay = true
        view.layer?.isOpaque = false
        view.colorPixelFormat = .bgra8Unorm
        view.clearColor = MTLClearColorMake(0, 0, 0, 0)
        view.delegate = context.coordinator
        return view
    }

    func updateNSView(_ view: MTKView, context: Context) {
        let coordinator = context.coordinator
        let changed = coordinator.dark != dark
        coordinator.dark = dark
        view.preferredFramesPerSecond = ProcessInfo.processInfo.isLowPowerModeEnabled ? 12 : 24
        if paused, let start = coordinator.runningSince {
            coordinator.elapsed += CACurrentMediaTime() - start
            coordinator.runningSince = nil
        } else if !paused && coordinator.runningSince == nil {
            coordinator.runningSince = CACurrentMediaTime()
        }
        if view.isPaused != paused {
            view.isPaused = paused
            view.enableSetNeedsDisplay = paused
        }
        if paused && (changed || !coordinator.hasDrawn) { view.needsDisplay = true }
    }

    static func dismantleNSView(_ view: MTKView, coordinator: Coordinator) {
        view.isPaused = true
        view.delegate = nil
    }
}

/// 只缓存射线轨迹。吸积盘的亮纹和轨道相位在 GPU 上按帧计算。
final class BlackHoleRenderer: @unchecked Sendable {
    static let shared = try? BlackHoleRenderer()
    let device: MTLDevice
    private let pipeline: MTLRenderPipelineState
    private let queue: MTLCommandQueue
    private let rays: MTLTexture
    private enum SetupError: Error { case noDevice, noTexture }

    init() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
            throw SetupError.noDevice
        }
        self.device = device
        self.queue = queue
        let library = try device.makeLibrary(source: Self.metal, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "orbitVertex")
        descriptor.fragmentFunction = library.makeFunction(name: "orbitDisk")
        descriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        pipeline = try device.makeRenderPipelineState(descriptor: descriptor)
        let width = 2048, height = 321
        let spec = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .r32Float, width: width, height: height, mipmapped: false)
        spec.usage = .shaderRead
        spec.storageMode = .shared
        guard let table = device.makeTexture(descriptor: spec) else { throw SetupError.noTexture }
        let values = Self.orbits(width: width, height: height)
        values.withUnsafeBytes {
            table.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0,
                          withBytes: $0.baseAddress!, bytesPerRow: width * MemoryLayout<Float>.stride)
        }
        rays = table
    }

    // 以史瓦西半径为单位，u = 1/r。球对称近似下 u'' = 1.5 u² - u。
    // 横轴按临界撞击参数 b_c = 3√3 / 2 归一，纵轴为射线扫过的方位角。
    static func orbits(width: Int, height: Int) -> [Float] {
        var grid = [Float](repeating: 0, count: width * height)
        let step = 3 * Double.pi / Double(height - 1)
        for x in 0..<width {
            let impact = 6 * (Double(x) + 0.5) / Double(width) * 1.5 * sqrt(3.0)
            var prior = 0.0
            var u = sin(step) / impact
            for y in 1..<height {
                if u >= 1 { u = 1 }
                else if u <= 0 { u = 0 }
                else {
                    let next = 2 * u - prior + step * step * u * (1.5 * u - 1)
                    prior = u
                    grid[y * width + x] = Float(u)
                    u = next
                    continue
                }
                grid[y * width + x] = Float(u)
            }
        }
        return grid
    }

    @discardableResult
    func render(to target: MTLTexture, time: Float, dark: Bool,
                presenting drawable: CAMetalDrawable? = nil) -> MTLCommandBuffer? {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = target
        pass.colorAttachments[0].loadAction = .dontCare
        pass.colorAttachments[0].storeAction = .store
        guard let buffer = queue.makeCommandBuffer(),
              let encoder = buffer.makeRenderCommandEncoder(descriptor: pass) else { return nil }
        var params = SIMD4<Float>(Float(target.width), Float(target.height), time, dark ? 1 : 0)
        encoder.setRenderPipelineState(pipeline)
        encoder.setFragmentTexture(rays, index: 0)
        encoder.setFragmentBytes(&params, length: MemoryLayout.size(ofValue: params), index: 0)
        encoder.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        encoder.endEncoding()
        if let drawable { buffer.present(drawable) }
        buffer.commit()
        return buffer
    }

    // SwiftPM 与独立 .app 共用同一份内置着色器，不依赖网络或另装编译工具。
    private static let metal = #"""
    #include <metal_stdlib>
    using namespace metal;

    vertex float4 orbitVertex(uint i [[vertex_id]]) {
        return float4(i == 1 ? 3.0 : -1.0, i == 2 ? 3.0 : -1.0, 0, 1);
    }

    float hash21(float2 p) {
        float3 p3 = fract(float3(p.xyx) * float3(0.1031, 0.1030, 0.0973));
        p3 += dot(p3, p3.yzx + 33.33);
        return fract((p3.x + p3.y) * p3.z);
    }

    float noise(float2 p) {
        float2 base = floor(p), q = fract(p);
        q = q*q*(3.-2.*q);
        return mix(mix(hash21(base),hash21(base+float2(1,0)),q.x),
                   mix(hash21(base+float2(0,1)),hash21(base+1.),q.x),q.y);
    }

    float diskEmission(float radius, float phi, float t) {
        if (radius <= 2.75 || radius >= 13.) return 0.;
        float x = log(radius/2.75);
        float phase = phi - t*1.1*pow(2.75/radius,1.5);
        float warp = 0.14*sin(4.*phase + 11.*x) + 0.075*sin(7.*phase-21.*x);
        float lanes = noise(float2(49.*x + warp, 1.9*sin(phase)+0.9*cos(3.*phase)));
        float grain = noise(float2(121.*x + warp, 5.*sin(phase)+cos(7.*phase)));
        float ripple = 0.5+0.5*cos(85.*x + 2.4*lanes + 1.3*sin(3.*phase));
        float clouds = 0.5+0.5*sin(3.*phase - 7.*x + sin(6.*phase + x));
        float knots = 0.25 + 0.18*grain + 0.43*ripple + 0.9*lanes*lanes + 0.55*clouds;
        float profile = smoothstep(2.75,3.22,radius)*(1.-smoothstep(7.0,13.,radius));
        return knots*profile*pow(3.15/radius,1.35);
    }

    float3 rayColor(float2 p, float time, texture2d<float> orbits) {
        constexpr sampler linearSampler(coord::normalized, address::clamp_to_edge, filter::linear);
        float r = max(length(p),0.0001);
        float2 dir = p/r;
        float inc = 0.067 + 0.008*sin(2.*M_PI_F*time/24.);
        float phi = atan2(sin(inc),-dir.y*cos(inc));
        float3 light = 0.;
        // 同一条光线与赤道平面的前后交点。内圈的次级像逐次减弱。
        float remain = 1.;
        for (int j=0; j<3; ++j) {
            float a = phi + float(j)*M_PI_F;
            float v = (a/(3.*M_PI_F)*320.+0.5)/321.;
            float u = orbits.sample(linearSampler,float2(r/6.,v)).x;
            if (u < 1./13. || u > 1./2.75) continue;
            float radius = 1./u;
            float theta = atan2(sin(a)*dir.x,cos(a));
            float energy = diskEmission(radius,theta,time);
            // 差速不能随运行时间无限卷绕。在同一轨道上平滑交接相位。
            if (time > 16.) {
                energy = mix(energy,diskEmission(radius,theta,time-24.),smoothstep(16.,24.,time));
            }
            float boost = 1. - 0.29*dir.x;
            float3 hue = mix(float3(1.,0.68,0.37),float3(1.,0.36,0.13),smoothstep(2.75,11.,radius));
            hue.gb *= 1.-0.12*dir.x;
            light += remain * hue * energy * boost * (j==0 ? 2.6 : (j==1 ? 1.85 : 0.78));
            remain *= 1.-smoothstep(0.,0.11,energy);
        }
        return light;
    }

    fragment float4 orbitDisk(float4 pixel [[position]], constant float4 &args [[buffer(0)]],
                              texture2d<float> orbits [[texture(0)]]) {
        float2 size=args.xy;
        float zoom=min(size.x/8.35,size.y/4.8);
        float2 v=(pixel.xy-size*0.5)/zoom;
        float2 p=float2(0.994*v.x-0.11*v.y,-0.11*v.x-0.994*v.y);
        float r=max(length(p),0.0001);
        float2 frame=abs(pixel.xy/size*2.-1.);
        float fade=(1.-smoothstep(.71,1.,frame.x))*(1.-smoothstep(.68,.99,frame.y));
        if(fade < 0.001) return 0.;
        float3 light = rayColor(p,args.z,orbits);
        // 近侧盘面和次级像压缩得最厉害，只在这些区域进行亚像素采样。
        if (abs(p.y)<0.42 || abs(r-1.)<0.12) {
            float2 subpixel = float2(-0.11,0.994)*0.34/zoom;
            light=(light+rayColor(p+subpixel,args.z,orbits)+rayColor(p-subpixel,args.z,orbits))/3.;
        }
        float distance=abs(r-1.);
        float photon=exp(-distance*zoom*1.65);
        float rim=exp(-distance*12.);
        float diskGlow=exp(-abs(p.y+0.115)*6.2)*exp(-0.18*p.x*p.x);
        float haze=(exp(-abs(r-1.45)*2.9)*0.18+0.12*exp(-0.5*r*r))*smoothstep(.92,1.25,r);
        float3 hot=float3(1.,.54,.21);
        light+=hot*(photon*1.05+0.18*rim+0.32*diskGlow+0.8*haze);
        // 倾斜星场随偏折角拉伸，边缘平滑融入窗口材质。
        float2 sky=p*(1.-0.74/(r*r+0.12))*17.;
        float star=hash21(floor(sky));
        float dust=step(0.946,star)*exp(-dot(fract(sky)-.5,fract(sky)-.5)*96.)*smoothstep(1.,1.18,r);
        float core=1.-smoothstep(.98,1.1,r);
        float3 base=float3(.006,.007,.014) + float3(.032,.028,.060)*(1.-core);
        float3 mapped=1.-exp(-light);
        mapped+=smoothstep(.4,2.6,light.r)*float3(.05,.08,.14);
        float diskMask=smoothstep(0.,0.36,light.r);
        float shadow=max(core,exp(-max(r-1.,0.)*1.65));
        float opacity=max(shadow,max(diskMask,diskGlow*.55));
        opacity=max(opacity,dust*.78);
        opacity=max(opacity,args.w*0.52*exp(-0.05*r*r));
        float3 col=base+mapped+float3(.69,.81,1.)*dust*(1.-diskMask);
        float alpha=fade*opacity;
        return float4(min(col,float3(1.))*alpha,alpha);
    }
    """#
}
