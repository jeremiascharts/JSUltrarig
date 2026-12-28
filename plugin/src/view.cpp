// What is seen of the plugin on Windows: a window inside the project's and, in it, the page that the program
// serves. It can do what it can in the app (`src/window.c`), but there are as many as instances, and the
// frame and its keys are the project's. Without WebView2, the page goes to the person's browser.
#define UNICODE
#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <stdlib.h>
#include <wchar.h>
#pragma GCC diagnostic ignored "-Wunknown-pragmas" // (those of Microsoft's header)
#include "WebView2.h"
#include "engine.h"

#define PAPER RGB(7, 24, 25)
#define INK RGB(234, 240, 234)
#define COUNT(a) (sizeof(a) / sizeof(*(a)))

static const PCWSTR className = L"JSUltraRigPlugin";
static const PCWSTR elsewhere =
    L"JS UltraRig está abierto en tu navegador.\n\nSi no ves la página, haz clic aquí.";
enum { LINK = WM_APP + 1 }; // an address for the browser, from the events of WebView2

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l);

// The plugin's own file, and not the program that has it open.
static HMODULE module(DWORD how) {
    HMODULE m = NULL;
    GetModuleHandleEx(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | how, (PCWSTR)proc, &m);
    return m;
}

// This thread sees the screen's scale as a window does, until the end of the block. (Some DAWs open their
// plugins' windows in another way than their own, and WebView2 can leave it as it likes.)
struct As {
    DPI_AWARENESS_CONTEXT was;
    As(HWND h) : was(SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h))) {}
    ~As() { SetThreadDpiAwarenessContext(was); }
};

// Something of WebView2's, or for it, held until the end of the block or of the line.
template <class I> struct Held {
    I *it;
    ~Held() {
        if (it)
            it->Release();
    }
    I *operator->() const { return it; }
    operator I *() const { return it; }
};

// An answer or an event of WebView2, for a function of the instance's, which stays in memory for as long as
// this does. If what it was about has been closed meanwhile, nobody is told.
template <class S, class I, class A, class B> struct Ear final : I {
    S *to;
    const IID &mine;
    void (S::*call)(A, B);
    int turn;
    LONG count = 1;

    Ear(S *s, const IID &iid, void (S::*f)(A, B)) : to(s), mine(iid), call(f), turn(s->turn) {
        InterlockedIncrement(&to->count);
    }
    ~Ear() { to->release(); }
    static void *operator new(size_t n) noexcept { return malloc(n); } // (C++'s library isn't linked)
    static void operator delete(void *it) { free(it); }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID wanted, void **out) override {
        *out = IsEqualIID(wanted, mine) || IsEqualIID(wanted, __uuidof(IUnknown)) ? this : NULL;
        if (!*out)
            return E_NOINTERFACE;
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return (ULONG)InterlockedIncrement(&count); }
    ULONG STDMETHODCALLTYPE Release() override {
        LONG left = InterlockedDecrement(&count);
        if (!left)
            delete this;
        return (ULONG)left;
    }
    HRESULT STDMETHODCALLTYPE Invoke(A a, B b) override {
        As its(to->win);
        if (turn == to->turn)
            (to->*call)(a, b);
        return S_OK;
    }
};
#define EAR(name, call) ear<ICoreWebView2##name##Handler>(IID_ICoreWebView2##name##Handler, &Sight::call)

struct Sight {
    Engine *engine;
    void (*tick)(void *with);
    void *with;
    LONG count; // who needs this in memory: the plugin, and each Ear
    BOOL com;   // COM was begun for this
    HWND win;
    ICoreWebView2Controller *view;
    ICoreWebView2_11 *web;
    enum State { NOTHING, ASKED, HERE } state; // the page's,
    int ticks;                                 // and for how long, in fifths of a second
    BOOL wrong;                                // it failed
    int tries, turn;                           // how many times in a row; and how many it was closed
    BOOL seen;                                 // it was told that it is on the screen,
    POINT at;                                  // and where
    BOOL outside, opened;          // it is for the browser; this time it was opened there already
    WCHAR page[1024], words[1024]; // its address; and what is read in its place, or ""

    void release() {
        if (InterlockedDecrement(&count))
            return;
        if (com)
            CoUninitialize();
        free(this);
    }
    template <class I, class A, class B> Held<I> ear(const IID &iid, void (Sight::*call)(A, B)) {
        return {new Ear<Sight, I, A, B>(this, iid, call)};
    }

    // ---- The window

    void make(HWND parent) {
        HMODULE here = module(GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT);
        WNDCLASS c = {CS_HREDRAW | CS_VREDRAW, proc, 0, 0, here, NULL, LoadCursor(NULL, IDC_ARROW),
                      CreateSolidBrush(PAPER), NULL, className};
        if (!RegisterClass(&c)) // (another instance did)
            DeleteObject(c.hbrBackground);
        win = CreateWindowEx(0, className, NULL, WS_CHILD | WS_CLIPCHILDREN, 0, 0, 0, 0, parent, NULL, here,
                             NULL);
        if (!win)
            return;
        SetWindowLongPtr(win, GWLP_USERDATA, (LONG_PTR)this);
        SetTimer(win, 1, 200, NULL);
    }

    void drop() {
        SetWindowLongPtr(win, GWLP_USERDATA, 0); // (it only hears of its end when it is the project's doing)
        close();
        DestroyWindow(win);
        win = NULL;
    }

    int px(int v) { return MulDiv(v, (int)GetDpiForWindow(win), 96); }

    void paint() {
        const UINT how = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX;
        PAINTSTRUCT ps;
        RECT r, needed;
        HDC dc = BeginPaint(win, &ps);
        HFONT font = CreateFont(-px(16), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                                L"Segoe UI");
        HGDIOBJ old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, INK);
        GetClientRect(win, &r);
        InflateRect(&r, -px(24), -px(16));
        needed = r;
        DrawText(dc, words, -1, &needed, how | DT_CALCRECT);
        if (needed.bottom < r.bottom)
            r.top += (r.bottom - needed.bottom) / 2;
        DrawText(dc, words, -1, &r, how);
        SelectObject(dc, old);
        DeleteObject(font);
        EndPaint(win, &ps);
    }

    void focus() {
        if (view)
            view->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }

    void fit() {
        RECT r;
        if (view && GetClientRect(win, &r))
            view->put_Bounds(r);
    }

    // The page is told when it is seen: before, it could stay blank; and unseen it stops drawing, which is
    // left for the sound. And where it is, for its lists and dialogs, which are windows of their own.
    void show() {
        BOOL now = !words[0] && IsWindowVisible(win) && !IsIconic(GetAncestor(win, GA_ROOT));
        POINT p = {};
        if (!view)
            return;
        if (now != seen) {
            view->put_IsVisible(seen = now);
            if (now && GetFocus() == win) // (it came before the page could take it)
                focus();
        }
        ClientToScreen(win, &p);
        if (p.x != at.x || p.y != at.y) {
            view->NotifyParentWindowPositionChanged();
            at = p;
        }
    }

    // ---- The page, with WebView2. Its events only leave word of what happened, since it waits for them

    void be(State now) {
        state = now;
        ticks = 0;
    }

    void open() {
        static decltype(&CreateCoreWebView2EnvironmentWithOptions) create;
        WCHAR path[1024 + 32];
        be(ASKED);
        if (!create) {
            // (and it stays in memory from here on: an answer can come after the project has let go of it)
            GetModuleFileName(module(GET_MODULE_HANDLE_EX_FLAG_PIN), path, 1024);
            wcscpy(wcsrchr(path, L'\\') + 1, L"WebView2Loader.dll");
            HMODULE dll = LoadLibraryEx(path, NULL, LOAD_WITH_ALTERED_SEARCH_PATH);
            if (dll)
                create = (decltype(create))(void *)GetProcAddress(
                    dll, "CreateCoreWebView2EnvironmentWithOptions");
        }
        // (0, 1 or 2: how this window sees the screen's scale. It isn't always as the DAW does, nor as
        // another DAW; and the pages of a folder share a process, which can only see it in one way)
        ExpandEnvironmentStrings(L"%LOCALAPPDATA%\\JS UltraRig\\plugin\\WebView2\\0", path, COUNT(path));
        path[wcslen(path) - 1] += (WCHAR)GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext());
        SHCreateDirectoryEx(NULL, path, NULL);
        com = com || SUCCEEDED(CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
        wrong = !com || !create ||
                FAILED(create(NULL, path, NULL, EAR(CreateCoreWebView2EnvironmentCompleted, environment)));
    }

    void environment(HRESULT hr, ICoreWebView2Environment *made) {
        wrong = FAILED(hr) || !made ||
                FAILED(made->CreateCoreWebView2Controller(
                    win, EAR(CreateCoreWebView2ControllerCompleted, controller)));
    }

    void controller(HRESULT hr, ICoreWebView2Controller *made) {
        const COREWEBVIEW2_COLOR paper = {255, GetRValue(PAPER), GetGValue(PAPER), GetBValue(PAPER)};
        Held<ICoreWebView2Controller2> view2 = {};
        Held<ICoreWebView2> any = {};
        Held<ICoreWebView2Settings> some = {};
        Held<ICoreWebView2Settings6> s = {};
        EventRegistrationToken t; // (to take a handler away: none is, they go with the page)
        wrong = FAILED(hr) || !made;
        if (wrong)
            return;
        made->AddRef();
        view = made;
        view->put_IsVisible(seen = FALSE); // (it is white until there is something in it)
        fit();
        wrong = FAILED(view->QueryInterface(IID_ICoreWebView2Controller2, (void **)&view2.it)) ||
                FAILED(view2->put_DefaultBackgroundColor(paper)) ||
                FAILED(view->get_CoreWebView2(&any.it)) ||
                FAILED(any->QueryInterface(IID_ICoreWebView2_11, (void **)&web)) ||
                FAILED(web->get_Settings(&some.it)) ||
                FAILED(some->QueryInterface(IID_ICoreWebView2Settings6, (void **)&s.it)) ||
                // Off: what a browser has and an app doesn't. (One that fails leaves its mark in them all)
                FAILED(s->put_IsStatusBarEnabled(FALSE) | s->put_AreDevToolsEnabled(FALSE) |
                       s->put_IsPasswordAutosaveEnabled(FALSE) | s->put_IsGeneralAutofillEnabled(FALSE) |
                       s->put_AreBrowserAcceleratorKeysEnabled(FALSE) | s->put_IsZoomControlEnabled(FALSE) |
                       s->put_IsBuiltInErrorPageEnabled(FALSE) | s->put_IsPinchZoomEnabled(FALSE) |
                       s->put_IsSwipeNavigationEnabled(FALSE) | s->put_IsWebMessageEnabled(FALSE) |
                       s->put_AreHostObjectsAllowed(FALSE)) ||
                FAILED(web->add_ContextMenuRequested(EAR(ContextMenuRequestedEvent, menu), &t)) ||
                FAILED(web->add_NavigationStarting(EAR(NavigationStartingEvent, starting), &t)) ||
                FAILED(web->add_FrameNavigationStarting(EAR(NavigationStartingEvent, frameStarting), &t)) ||
                FAILED(web->add_ContentLoading(EAR(ContentLoadingEvent, arrived), &t)) ||
                FAILED(web->add_NavigationCompleted(EAR(NavigationCompletedEvent, completed), &t)) ||
                FAILED(web->add_NewWindowRequested(EAR(NewWindowRequestedEvent, newWindow), &t)) ||
                FAILED(web->add_PermissionRequested(EAR(PermissionRequestedEvent, permission), &t)) ||
                FAILED(web->add_ProcessFailed(EAR(ProcessFailedEvent, failed), &t)) ||
                FAILED(web->Navigate(page));
    }

    void close() {
        ICoreWebView2Controller *v = view; // (closing it can bring messages, and they look at these)
        ICoreWebView2_11 *w = web;
        view = NULL;
        web = NULL;
        turn++;
        wrong = FALSE;
        be(NOTHING);
        if (w)
            w->Release();
        if (v) {
            v->Close();
            v->Release();
        }
    }

    // Whose an address is: 2, this page's; 1, another of the program's (each pedal's editor has its own
    // port); 0, somebody else's. The port is read to its end, because "http://127.0.0.1:48190.com" and
    // "http://127.0.0.1:48190@other.com" begin the same.
    int whose(PCWSTR url) {
        static const WCHAR here[] = L"http://127.0.0.1:";
        const size_t first = COUNT(here) - 1;
        if (!wcsncmp(url, L"blob:", 5))
            url += 5;
        if (wcsncmp(url, here, first))
            return 0;
        size_t n = first + wcsspn(url + first, L"0123456789");
        if (n == first || (url[n] && !wcschr(L"/?#", url[n])))
            return 0;
        return !wcsncmp(url, page, n) && page[n] == L'/' ? 2 : 1;
    }

    // To the person's browser. The text is ours to free from here on.
    void link(LPWSTR url) {
        if (url && (!wcsncmp(url, L"https://", 8) || !wcsncmp(url, L"http://", 7)) &&
            PostMessage(win, LINK, 0, (LPARAM)url))
            return;
        CoTaskMemFree(url);
    }

    // Nothing but the program's own pages is ever seen in the window.
    void gate(ICoreWebView2NavigationStartingEventArgs *e, BOOL frame) {
        LPWSTR url = NULL;
        e->get_Uri(&url);
        if (url && (frame ? whose(url) || !wcsncmp(url, L"about:", 6) || !wcsncmp(url, L"data:", 5)
                          : whose(url) == 2))
            CoTaskMemFree(url);
        else {
            e->put_Cancel(TRUE);
            link(url);
        }
    }
    void starting(ICoreWebView2 *, ICoreWebView2NavigationStartingEventArgs *e) { gate(e, FALSE); }
    void frameStarting(ICoreWebView2 *, ICoreWebView2NavigationStartingEventArgs *e) { gate(e, TRUE); }

    void newWindow(ICoreWebView2 *, ICoreWebView2NewWindowRequestedEventArgs *e) {
        LPWSTR url = NULL;
        e->put_Handled(TRUE);
        e->get_Uri(&url);
        link(url);
    }

    void arrived(ICoreWebView2 *, ICoreWebView2ContentLoadingEventArgs *e) {
        BOOL error = TRUE;
        e->get_IsErrorPage(&error);
        if (!error)
            be(HERE);
    }

    // Once it is there, what fails is only a link: one to the outside, or one that is a file to keep.
    void completed(ICoreWebView2 *, ICoreWebView2NavigationCompletedEventArgs *e) {
        BOOL ok = FALSE;
        e->get_IsSuccess(&ok);
        if (!ok && state != HERE)
            wrong = TRUE;
    }

    void failed(ICoreWebView2 *, ICoreWebView2ProcessFailedEventArgs *e) {
        COREWEBVIEW2_PROCESS_FAILED_KIND kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
        e->get_ProcessFailedKind(&kind); // (if it can't even say which, the same)
        if (kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED ||
            kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED ||
            kind == COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED)
            wrong = TRUE; // (the others come back by themselves)
    }

    // The person is asked nothing. Our own pages can do what they need: copy and paste, open captures,
    // keep several presets, call their server. The rest, and the rest of the pages, can't do anything.
    void permission(ICoreWebView2 *, ICoreWebView2PermissionRequestedEventArgs *e) {
        COREWEBVIEW2_PERMISSION_KIND kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
        Held<ICoreWebView2PermissionRequestedEventArgs3> e3 = {};
        LPWSTR url = NULL;
        e->get_PermissionKind(&kind);
        e->get_Uri(&url);
        BOOL yes = url && whose(url) &&
                   (kind == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ ||
                    kind == COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE ||
                    kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS ||
                    kind == COREWEBVIEW2_PERMISSION_KIND_LOOPBACK_NETWORK);
        CoTaskMemFree(url);
        e->put_State(yes ? COREWEBVIEW2_PERMISSION_STATE_ALLOW : COREWEBVIEW2_PERMISSION_STATE_DENY);
        // (nor is it written down, for another version to answer something else. An old one can't)
        if (SUCCEEDED(e->QueryInterface(IID_ICoreWebView2PermissionRequestedEventArgs3, (void **)&e3.it)))
            e3->put_SavesInProfile(FALSE);
    }

    // A browser's menu (go back, print...) makes no sense here; to cut and paste a text, it does.
    void menu(ICoreWebView2 *, ICoreWebView2ContextMenuRequestedEventArgs *e) {
        Held<ICoreWebView2ContextMenuTarget> target = {};
        BOOL text = FALSE;
        e->get_ContextMenuTarget(&target.it);
        if (target)
            target->get_IsEditable(&text);
        if (!text)
            e->put_Handled(TRUE);
    }

    // ---- What is done about it all

    void browse() {
        opened = TRUE;
        ShellExecute(win, L"open", page, NULL, NULL, SW_SHOWNORMAL);
    }

    // Five times a second, while it is in a window of the project's. (It isn't timed by the clock: a project
    // that is opening can keep this thread for a minute, and what WebView2 has to say with it.)
    void look() {
        char said[1024];
        WCHAR text[1024];
        BOOL there = engine_page(engine, said, sizeof(said));
        MultiByteToWideChar(CP_UTF8, 0, said, -1, text, COUNT(text));
        if (there && wcscmp(page, text)) {
            wcscpy(page, text);
            if (web) { // (the program began again)
                be(ASKED);
                wrong = FAILED(web->Navigate(page));
            }
        }
        if (there && !outside) {
            if (wrong) { // (it is tried again, twice. A good minute forgives the times before)
                tries = state == HERE && ticks > 60 * 5 ? 1 : tries + 1;
                outside = tries == 3;
                close();
                ticks = -2; // (in half a second)
            } else if (state == ASKED && ticks > 15 * 5) {
                outside = TRUE;
                close();
            } else if (state == NOTHING && ticks > 0)
                open();
        }
        PCWSTR now = !there ? text : outside ? elsewhere : state == HERE ? L"" : L"Abriendo JS UltraRig…";
        if (wcscmp(words, now)) {
            wcscpy(words, now);
            InvalidateRect(win, NULL, TRUE);
        }
        show();
        if (there && outside && !opened)
            browse();
    }

    LRESULT got(HWND h, UINT m, WPARAM w, LPARAM l) {
        switch (m) {
        case WM_TIMER:
            ticks++;
            if (GetWindowLong(win, GWL_STYLE) & WS_VISIBLE)
                look();
            tick(with); // (the last: the project may do anything when it is told)
            return 0;
        case WM_PAINT:
            return paint(), 0;
        case WM_SIZE:
            return fit(), 0;
        case WM_SETFOCUS:
            return focus(), 0;
        case WM_LBUTTONUP:
            if (!wcscmp(words, elsewhere))
                browse();
            return 0;
        case LINK:
            ShellExecute(h, L"open", (PCWSTR)l, NULL, NULL, SW_SHOWNORMAL);
            CoTaskMemFree((void *)l);
            return 0;
        case WM_DESTROY: // (the project destroyed its window without a word, and this one with it)
            close();
            break;
        case WM_NCDESTROY: // (another, for the ticks to go on)
            make(HWND_MESSAGE);
            break;
        }
        return DefWindowProc(h, m, w, l);
    }
};

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    Sight *s = (Sight *)GetWindowLongPtr(h, GWLP_USERDATA);
    if (!s)
        return DefWindowProc(h, m, w, l);
    InterlockedIncrement(&s->count); // (what it does can end in `sight_free`)
    LRESULT r = s->got(h, m, w, l);
    s->release();
    return r;
}

Sight *sight_new(Engine *engine, void (*tick)(void *with), void *with) {
    Sight *s = (Sight *)calloc(1, sizeof(Sight));
    s->engine = engine;
    s->tick = tick;
    s->with = with;
    s->count = 1;
    s->make(HWND_MESSAGE);
    return s;
}

void sight_free(Sight *s) {
    s->drop();
    // (the last one can: a DLL's classes would stay when it goes, without their procedure)
    UnregisterClass(className, module(GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT));
    s->release();
}

void sight_put(Sight *s, void *parent, int w, int h) {
    HWND to = (HWND)parent;
    As its(to ? to : s->win);
    if (!to) {
        ShowWindow(s->win, SW_HIDE);
        s->show();
        if (s->state != Sight::HERE) // (half made, it would be finished out of sight, and never be seen)
            s->close();
        SetParent(s->win, HWND_MESSAGE);
        return;
    }
    engine_start(s->engine);
    s->opened = FALSE;
    SetParent(s->win, to);
    if (GetAncestor(s->win, GA_PARENT) != to) { // (it can't, if that one sees another scale: born there)
        s->drop();
        s->make(to);
    }
    SetWindowPos(s->win, HWND_TOP, 0, 0, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    PostMessage(s->win, WM_TIMER, 0, 0); // (as soon as the project has shown its own)
}

void sight_size(Sight *s, int w, int h) {
    As its(s->win);
    SetWindowPos(s->win, NULL, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
}
