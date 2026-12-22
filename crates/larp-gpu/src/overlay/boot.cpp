// A non-activating owned surface: Present(1) follows the display independently
// of the title's menu cadence. All graphics objects live on the splash thread.
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <chrono>
#include <memory>
#include <algorithm>
using Microsoft::WRL::ComPtr;

static const char shader[] = R"HLSL(
Texture2D scene : register(t0), mark : register(t1), label : register(t2);
SamplerState linearClamp : register(s0);
cbuffer Params { float t, aspect, textWidth, ready; float2 size; float opacity, unused; };
float4 vs(uint i:SV_VertexID):SV_Position {
    return float4((i & 1)*4.0-1.0, 1.0-(i >> 1)*4.0, 0, 1);
}
float4 ps(float4 pos:SV_Position):SV_Target {
    float2 frame = float2(1920,1080);
    float2 p = (pos.xy-size*.5)/min(size.x/1920,size.y/1080)+frame*.5;
    if(any(p<0)||any(p>=frame)) return float4(.018,.02,.04,1);
    // A fixed aperture with overscan at both extrema of the pan.
    float2 uv = (p/frame-.5)*(.961+.012*sin(.38*t))+.5+float2(.009*cos(.38*t),.005*sin(.47*t));
    float3 col = scene.SampleLevel(linearClamp,uv,0).rgb;
    float2 q = p-float2(300+3*sin(t),474+10*sin(1.55*t));
    float2 bevel = max(abs(q)-65,0);
    float depth = 50-length(bevel);
    // Soft dark outer drop shadow separating the badge from the bright neon background
    float shadowDist = max(0,-depth);
    if(depth<=0 && shadowDist<40) {
        float shadowAlpha = exp(-shadowDist*.09)*.62;
        col *= 1-shadowAlpha;
    }
    if(depth>0) {
        float2 normal = sign(q)*bevel/max(.001,length(bevel));
        float rim = pow(saturate(1-depth/20),1.55);
        float2 lens = uv-normal*rim*16.3/frame;
        float3 glass = scene.SampleLevel(linearClamp,lens,0).rgb;
        float glint = .55+.42*dot(normal,float2(cos(t*.7),sin(t*.7)));
        // Deep smoked obsidian glass + crisp cyan-tinted rim glint
        glass = glass*.14+float3(.015,.022,.048)+glint*(.26*rim+.82*exp(-depth*.58))*float3(.72,.88,1.05);
        // Subtle inner drop shadow beneath the rM glyph for extra legibility
        float shadowA = mark.SampleLevel(linearClamp,(q-float2(3,5))/230+.5,0).a;
        glass *= 1-shadowA*.55;
        float4 logo = mark.SampleLevel(linearClamp,q/230+.5,0);
        float3 logoRgb = saturate(logo.rgb*1.18);
        col = lerp(col,glass*(1-logo.a)+logoRgb,saturate(depth*1.8));
    }
    col *= 1-.85*smoothstep(740,1080,p.y);
    float2 local = p-float2(1820,1000);
    if(ready<.5) {
        float ring = saturate(2.6-abs(length(local)-16));
        if(ring>0) col=lerp(col,float3(.24,.84,1),ring*smoothstep(.08,.22,frac(atan2(local.y,local.x)/6.283185-t)));
    }
    float2 xy=(local+float2(textWidth+(ready>.5?-20:30),34))/float2(textWidth,68);
    if(all(xy>=0)&&all(xy<=1)) {
        float4 txt=label.SampleLevel(linearClamp,xy,0);
        col=col*(1-txt.a)+txt.rgb;
    }
    return float4(col,1);
}
)HLSL";

using Status = int (*)(unsigned char*, unsigned*);
static HWND g_splash_game = nullptr;
static void focus_game_window(HWND splash) {
    HWND owner = g_splash_game ? g_splash_game : GetWindow(splash, GW_OWNER);
    if(owner && IsWindow(owner)) {
        if(IsIconic(owner)) ShowWindow(owner, SW_RESTORE);
        SetForegroundWindow(owner);
    }
}
static LRESULT CALLBACK proc(HWND w, UINT msg, WPARAM a, LPARAM b) {
    if(msg==WM_MOUSEACTIVATE) {
        focus_game_window(w);
        return MA_NOACTIVATE;
    }
    if(msg==WM_LBUTTONDOWN || msg==WM_RBUTTONDOWN) {
        focus_game_window(w);
        return 0;
    }
    return DefWindowProcW(w,msg,a,b);
}

// Return number of visible presents, or a negative initialization error.
extern "C" int remono_splash(HWND game, const unsigned char* art, Status status) {
    g_splash_game = game;
    struct GameGuard { ~GameGuard(){ g_splash_game = nullptr; } } gameGuard;
    auto instance=GetModuleHandleW(nullptr);
    WNDCLASSW wc{};
    wc.lpfnWndProc=proc; wc.hInstance=instance; wc.lpszClassName=L"reMono.Boot";
    if(!RegisterClassW(&wc)) return -1;
    struct Registration { WNDCLASSW wc; ~Registration(){UnregisterClassW(wc.lpszClassName,wc.hInstance);} } registration{wc};
    HWND w=CreateWindowExW(WS_EX_NOACTIVATE|WS_EX_TOOLWINDOW,wc.lpszClassName,L"",WS_POPUP,
        0,0,1,1,game,nullptr,instance,nullptr);
    if(!w) return -2;
    struct Window { HWND w; ~Window(){DestroyWindow(w);} } window{w};
    DXGI_SWAP_CHAIN_DESC sd{};
    sd.BufferDesc.Width=sd.BufferDesc.Height=2;
    sd.BufferDesc.Format=DXGI_FORMAT_R8G8B8A8_UNORM;
    sd.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT; sd.SampleDesc.Count=1;
    sd.BufferCount=2; sd.OutputWindow=w; sd.Windowed=TRUE; sd.SwapEffect=DXGI_SWAP_EFFECT_FLIP_DISCARD;
    ComPtr<ID3D11Device> device; ComPtr<ID3D11DeviceContext> ctx; ComPtr<IDXGISwapChain> swap;
    if(FAILED(D3D11CreateDeviceAndSwapChain(nullptr,D3D_DRIVER_TYPE_HARDWARE,nullptr,0,nullptr,0,
        D3D11_SDK_VERSION,&sd,&swap,&device,nullptr,&ctx))) return -3;
    ComPtr<ID3DBlob> vs,ps;
    if(FAILED(D3DCompile(shader,sizeof(shader)-1,nullptr,nullptr,nullptr,"vs","vs_5_0",0,0,&vs,nullptr)) ||
       FAILED(D3DCompile(shader,sizeof(shader)-1,nullptr,nullptr,nullptr,"ps","ps_5_0",0,0,&ps,nullptr))) return -4;
    ComPtr<ID3D11VertexShader> vertex; ComPtr<ID3D11PixelShader> pixel;
    if(FAILED(device->CreateVertexShader(vs->GetBufferPointer(),vs->GetBufferSize(),nullptr,&vertex)) ||
       FAILED(device->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,&pixel))) return -5;
    ctx->VSSetShader(vertex.Get(),nullptr,0); ctx->PSSetShader(pixel.Get(),nullptr,0);
    ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    D3D11_SAMPLER_DESC ss{}; ss.Filter=D3D11_FILTER_MIN_MAG_MIP_LINEAR;
    ss.AddressU=ss.AddressV=ss.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
    ss.ComparisonFunc=D3D11_COMPARISON_NEVER; ss.MaxAnisotropy=1;
    ComPtr<ID3D11SamplerState> sampler;
    if(FAILED(device->CreateSamplerState(&ss,&sampler))) return -6;
    ctx->PSSetSamplers(0,1,sampler.GetAddressOf());
    D3D11_BUFFER_DESC bd{}; bd.ByteWidth=32; bd.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
    ComPtr<ID3D11Buffer> constants;
    if(FAILED(device->CreateBuffer(&bd,nullptr,&constants))) return -7;
    ctx->PSSetConstantBuffers(0,1,constants.GetAddressOf());
    auto texture=[&](UINT slot,UINT width,UINT height,const unsigned char* bytes){
        D3D11_TEXTURE2D_DESC d{}; d.Width=width; d.Height=height; d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
        d.Format=sd.BufferDesc.Format; d.BindFlags=D3D11_BIND_SHADER_RESOURCE; d.Usage=D3D11_USAGE_IMMUTABLE;
        D3D11_SUBRESOURCE_DATA data{bytes,width*4,0};
        ComPtr<ID3D11Texture2D> tex; ComPtr<ID3D11ShaderResourceView> view;
        if(FAILED(device->CreateTexture2D(&d,&data,&tex)) || FAILED(device->CreateShaderResourceView(tex.Get(),nullptr,&view))) return false;
        ctx->PSSetShaderResources(slot,1,view.GetAddressOf()); return true;
    };
    if(!texture(0,1920,1080,art)||!texture(1,256,256,art+1920*1080*4)) return -8;
    ComPtr<ID3D11RenderTargetView> target;
    int width=0,height=0,frames=0; unsigned textWidth=0;
    auto text=std::make_unique<unsigned char[]>(1360*68*4);
    using Clock=std::chrono::steady_clock;
    auto start=Clock::now();
    auto lastZPost=start-std::chrono::seconds(1);
    while(IsWindow(game)&&IsWindow(w)) {
        MSG msg;
        while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)) DispatchMessageW(&msg);
        unsigned changed=0;
        int state=status(text.get(),&changed);
        if(state<0) break;
        if(changed){
            if(changed>1360 || !texture(2,changed,68,text.get())) return -9;
            textWidth=changed;
        }
        RECT r{}; POINT origin{};
        if(state==2 || !IsWindowVisible(game)||IsIconic(game)||!GetClientRect(game,&r)||!ClientToScreen(game,&origin)||r.right<2||r.bottom<2){
            if(IsWindowVisible(w)) ShowWindow(w,SW_HIDE);
            Sleep(16); continue;
        }
        if(width!=r.right||height!=r.bottom){
            width=r.right; height=r.bottom;
            ctx->OMSetRenderTargets(0,nullptr,nullptr); target.Reset();
            ComPtr<ID3D11Texture2D> back;
            if(FAILED(swap->ResizeBuffers(0,width,height,DXGI_FORMAT_UNKNOWN,0)) ||
               FAILED(swap->GetBuffer(0,IID_PPV_ARGS(&back))) || FAILED(device->CreateRenderTargetView(back.Get(),nullptr,&target))) return -10;
            D3D11_VIEWPORT vp{0,0,float(width),float(height),0,1}; ctx->RSSetViewports(1,&vp);
        }
        HMONITOR mon=MonitorFromWindow(game,MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{}; mi.cbSize=sizeof(mi);
        // Allow up to 2 px slack because borderless Composed Flip mode uses monitor_height - 1.
        bool fullMonitor=GetMonitorInfoW(mon,&mi)
            && origin.x<=mi.rcMonitor.left+2 && origin.y<=mi.rcMonitor.top+2
            && origin.x+width>=mi.rcMonitor.right-2 && origin.y+height>=mi.rcMonitor.bottom-2;
        HWND fg=GetForegroundWindow();
        bool gameFocused=(fg==game || fg==w);
        bool gameTopmost=(GetWindowLongPtrW(game,GWL_EXSTYLE)&WS_EX_TOPMOST)!=0;
        // Only hold topmost while the game actually has foreground focus; never steal Z-order during Alt-Tab.
        bool wantTopmost=gameFocused && (gameTopmost || fullMonitor);
        bool isTopmost=(GetWindowLongPtrW(w,GWL_EXSTYLE)&WS_EX_TOPMOST)!=0;
        // Verify that `w` is actually above `game` in Z-order: if the game window promoted
        // itself via SetWindowPos(..., HWND_TOPMOST, SWP_NOOWNERZORDER), `w` would otherwise
        // stay buried behind `game` until Alt-Tab.
        auto isAboveGame=[](HWND top, HWND below){
            for(HWND cur=GetWindow(below,GW_HWNDPREV); cur; cur=GetWindow(cur,GW_HWNDPREV)) {
                if(cur==top) return true;
            }
            return false;
        };
        bool above=isAboveGame(w,game);
        bool aboveFg=(!gameFocused && fg && fg!=w && fg!=game && isAboveGame(w,fg));
        RECT old{}; GetWindowRect(w,&old);
        bool moved=old.left!=origin.x||old.top!=origin.y||old.right!=origin.x+width||old.bottom!=origin.y+height;
        auto now=Clock::now();
        bool zCooldownOk=(now-lastZPost)>=std::chrono::milliseconds(100);
        // Use SWP_ASYNCWINDOWPOS + SWP_NOOWNERZORDER so cross-thread Z updates never stall Alt-Tab
        // or pull the owned `game` window back to the top when another app has focus.
        UINT asyncFlags=SWP_NOACTIVATE|SWP_NOOWNERZORDER|SWP_ASYNCWINDOWPOS;
        UINT moveFlags=moved ? 0 : (SWP_NOMOVE|SWP_NOSIZE);
        if(moved || wantTopmost!=isTopmost || (gameFocused && !above && zCooldownOk) || (aboveFg && zCooldownOk)) {
            if(wantTopmost) {
                SetWindowPos(w,HWND_TOPMOST,origin.x,origin.y,width,height,asyncFlags|moveFlags);
                lastZPost=now;
            } else {
                if(isTopmost) {
                    SetWindowPos(w,HWND_NOTOPMOST,origin.x,origin.y,width,height,asyncFlags|moveFlags);
                    if(!gameFocused && fg && fg!=w && fg!=game) {
                        SetWindowPos(w,fg,0,0,0,0,asyncFlags|SWP_NOMOVE|SWP_NOSIZE);
                    }
                    lastZPost=now;
                } else if(!gameFocused && aboveFg) {
                    // Drop splash behind the newly focused window so Alt-Tab reveals it immediately.
                    SetWindowPos(w,fg,0,0,0,0,asyncFlags|SWP_NOMOVE|SWP_NOSIZE);
                    lastZPost=now;
                } else if(gameFocused && !above) {
                    HWND prev=GetWindow(game,GW_HWNDPREV);
                    if(prev!=w) {
                        SetWindowPos(w,prev ? prev : HWND_TOP,origin.x,origin.y,width,height,asyncFlags|moveFlags);
                        lastZPost=now;
                    }
                } else if(moved) {
                    SetWindowPos(w,nullptr,origin.x,origin.y,width,height,asyncFlags|SWP_NOZORDER);
                }
            }
        }
        float params[8]={std::chrono::duration<float>(now-start).count(),0,float(textWidth),float(state),float(width),float(height)};
        ctx->UpdateSubresource(constants.Get(),0,nullptr,params,0,0);
        ctx->OMSetRenderTargets(1,target.GetAddressOf(),nullptr); ctx->Draw(3,0);
        HRESULT hr=swap->Present(1,0);
        if(FAILED(hr)) return -11;
        if(!IsWindowVisible(w)) {
            ShowWindow(w,SW_SHOWNOACTIVATE);
            if(wantTopmost) {
                SetWindowPos(w,HWND_TOPMOST,origin.x,origin.y,width,height,asyncFlags|SWP_NOMOVE|SWP_NOSIZE);
                lastZPost=now;
            }
        }
        if(hr==DXGI_STATUS_OCCLUDED) Sleep(32); else ++frames;
    }
    return frames;
}
