// The window. What is seen in it is a page that the program itself serves; here is only what a page
// cannot do: the frame and the screen, the MIDI inputs, the end of the session. The page is shown
// with WebView2, which comes with Windows 11; without it, in a window of Edge or Chrome.
#define UNICODE
#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#define CONST_VTABLE
#include <windows.h>
#include <dbt.h>
#include <dwmapi.h>
#include <mmsystem.h>
#include <objbase.h>
#include <shellapi.h>
#include <shobjidl.h>
#include <stdio.h>
#include <wchar.h>
#ifdef __GNUC__
#pragma GCC diagnostic ignored "-Wunknown-pragmas" // (those of Microsoft's header)
#endif
#include "WebView2.h"

// Rust. Always called from the window's thread. Texts are cut to the units there is room for.
enum { NONE, OPEN, AWAY, BUSY }; // the MIDI input: not chosen, open, unplugged, of another program
extern int app_url(WCHAR *out, size_t cap);     // starts it all. The page's address; or 0, and why not
extern void app_folder(WCHAR *out, size_t cap); // where a browser can keep its things
extern int app_place(int *place);               // left, top, right, bottom. 0: never, 2: maximised
extern void app_set_place(const int *place, int maximised);
extern void app_midi_name(WCHAR *out, size_t cap);        // the one that was chosen, or ""
extern void app_midi_list(const WCHAR *names, int state); // those there are, one per line
extern void app_midi(unsigned message);
extern int app_may_open(const WCHAR *version); // 0: WebView2 was the end of the program the last time
extern void app_opened(void);                  // and it wasn't
extern int app_close_asked(void); // 1: the page is being asked, and a window_... will come. 0: close
extern void app_end(void);        // silence, and everything saved: the program ends after this
extern void app_note(const WCHAR *line);

// (the first versions' name too: two at once would fight for the sound card)
static const PCWSTR className = L"JSUltraRigVirtual";
static const PCWSTR elsewhere =
    L"JS UltraRig está abierto en tu navegador.\n\nDeja esta ventana abierta mientras tocas:"
    L" al cerrarla se apaga.\n\nSi no ves la página, haz clic aquí.";
#define PAPER RGB(7, 24, 25)
#define INK RGB(234, 240, 234)
#define COUNT(a) (sizeof(a) / sizeof(*(a)))

// FRONT keeps its number: another copy of the program sends it, perhaps of another version.
enum { FRONT = WM_APP + 1, QUIT, WAIT, STAY, INPUTS,  // from Rust
       FULL, LOADED, RELOAD, AGAIN, ELEMENT, OUTSIDE }; // from the events of WebView2
enum { LATE = 1, RETRY, WATCH, CLOSING, DEVICES, SHOW };

static HWND volatile win;                             // (these two are read by any thread)
static volatile enum { INSIDE, BROWSER, WORDS } mode; // where the page is; or there are only `words`
static WCHAR page[1024], words[1200] = L"Abriendo JS UltraRig…";
static HMIDIIN port;
// The X was pressed: the page has not said anything yet, or the person is reading its question.
static enum { ASKED = 1, READING } asking;

static BOOL full, byKey; // full screen, and if it was F11 (or else, something of the page)
static WINDOWPLACEMENT before = {.length = sizeof(before)};

static ICoreWebView2Controller *view;
static ICoreWebView2 *web;
static BOOL hidden, waiting; // what the view was told last; RETRY is on its way
static ULONGLONG loaded;     // since when there is a page, or 0
static int tries;

static HANDLE browser; // Edge's or Chrome's process, when the page is there
static DWORD browserId;
static int missing; // times in a row that it had no window; -1: it has not had any yet

static int px(int v) { return MulDiv(v, (int)GetDpiForWindow(win), 96); }

static BOOL post(UINT what, WPARAM w, LPARAM l) {
    HWND to = win; // (once: its own thread can empty it meanwhile)
    return to && PostMessage(to, what, w, l);
}

static void note(PCWSTR what, HRESULT hr) {
    WCHAR line[256];
    swprintf(line, COUNT(line), L"Ventana: %.200ls (0x%08lX)", what, (unsigned long)hr);
    app_note(line);
}
static void check(PCWSTR what, HRESULT hr) {
    if (FAILED(hr))
        note(what, hr);
}

// ---- MIDI

static void closeMidi(void) {
    if (port) {
        midiInStop(port);
        midiInReset(port);
        midiInClose(port);
        port = NULL;
    }
}

// The MIDI inputs there are now, with the one that was chosen open if it is there.
static void listMidi(void) {
    static WCHAR names[64 * MAXPNAMELEN + 1];
    WCHAR name[MAXPNAMELEN], *end = names;
    app_midi_name(name, MAXPNAMELEN);
    closeMidi();
    *end = 0;
    int state = name[0] ? AWAY : NONE;
    UINT count = midiInGetNumDevs();
    for (UINT i = 0; i < count && i < 64; i++) {
        MIDIINCAPS caps;
        memset(&caps, 0, sizeof(caps));
        if (midiInGetDevCaps(i, &caps, sizeof(caps)) != MMSYSERR_NOERROR)
            continue; // (unplugged just now)
        caps.szPname[MAXPNAMELEN - 1] = 0; // (its driver wrote it)
        end += swprintf(end, MAXPNAMELEN + 1, L"%ls\n", caps.szPname);
        if (port || !name[0] || wcscmp(name, caps.szPname))
            continue;
        if (midiInOpen(&port, i, (DWORD_PTR)win, 0, CALLBACK_WINDOW) == MMSYSERR_NOERROR) {
            midiInStart(port);
            state = OPEN;
        } else {
            port = NULL;
            state = BUSY;
        }
    }
    app_midi_list(names, state);
}

// ---- The frame

static RECT workArea(const RECT *r) {
    MONITORINFO m = {.cbSize = sizeof(m)};
    GetMonitorInfo(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &m);
    return m.rcWork;
}

// Where it was, or in the middle of the screen; and always inside it, since screens come and go.
// The window is born there: moved later to a screen of another scale, Windows would resize it.
static RECT firstPlace(int *how) {
    int place[4] = {0};
    *how = app_place(place);
    RECT r = {place[0], place[1], place[2], place[3]};
    if (!*how) {
        int dpi = (int)GetDpiForSystem(), w = MulDiv(1360, dpi, 96), h = MulDiv(860, dpi, 96);
        SystemParametersInfo(SPI_GETWORKAREA, 0, &r, 0);
        if (w >= r.right - r.left || h >= r.bottom - r.top)
            *how = 2;
        InflateRect(&r, (w - (r.right - r.left)) / 2, (h - (r.bottom - r.top)) / 2);
    }
    RECT work = workArea(&r);
    int w = min(r.right - r.left, work.right - work.left);
    int h = min(r.bottom - r.top, work.bottom - work.top);
    int x = max(work.left, min(r.left, work.right - w));
    int y = max(work.top, min(r.top, work.bottom - h));
    SetRect(&r, x, y, x + w, y + h);
    return r;
}

static void savePlace(void) {
    WINDOWPLACEMENT now = before;
    RECT *r = &now.rcNormalPosition, work;
    if (mode != INSIDE || (!full && !GetWindowPlacement(win, &now)))
        return;
    // (a placement is counted from the corner that the taskbar leaves free)
    if (SystemParametersInfo(SPI_GETWORKAREA, 0, &work, 0))
        OffsetRect(r, work.left, work.top);
    const int place[4] = {r->left, r->top, r->right, r->bottom};
    BOOL large = now.showCmd == SW_SHOWMINIMIZED ? now.flags & WPF_RESTORETOMAXIMIZED
                                                 : now.showCmd == SW_SHOWMAXIMIZED;
    app_set_place(place, large != 0);
}

static void cover(void) {
    MONITORINFO m = {.cbSize = sizeof(m)};
    GetMonitorInfo(MonitorFromWindow(win, MONITOR_DEFAULTTONEAREST), &m);
    const RECT *r = &m.rcMonitor;
    SetWindowPos(win, HWND_TOP, r->left, r->top, r->right - r->left, r->bottom - r->top,
                 SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
}

// F11 asks for it, or the page for a part of itself (the editor's stage mode).
static void fullScreen(BOOL on) {
    if (on == full || mode != INSIDE)
        return;
    if (IsIconic(win))
        ShowWindow(win, SW_RESTORE);
    if (on && !GetWindowPlacement(win, &before))
        return;
    LONG_PTR style = GetWindowLongPtr(win, GWL_STYLE);
    full = on;
    if (on) {
        // (not maximised either: like that, the taskbar would stay on top)
        SetWindowLongPtr(win, GWL_STYLE, style & ~(LONG_PTR)(WS_OVERLAPPEDWINDOW | WS_MAXIMIZE));
        cover();
    } else {
        SetWindowLongPtr(win, GWL_STYLE, style | WS_OVERLAPPEDWINDOW);
        SetWindowPlacement(win, &before);
        SetWindowPos(win, NULL, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    }
}

static void dress(void) {
    static HICON icons[2];
    const BOOL yes = TRUE;
    const COLORREF paper = PAPER, ink = INK;
    // A dark title bar (20); and its border, itself and its text with the page's colours (34, 35 and
    // 36, since Windows 11). A Windows that doesn't know one of them refuses it, and that is all.
    DwmSetWindowAttribute(win, 20, &yes, sizeof(yes));
    DwmSetWindowAttribute(win, 34, &paper, sizeof(paper));
    DwmSetWindowAttribute(win, 35, &paper, sizeof(paper));
    DwmSetWindowAttribute(win, 36, &ink, sizeof(ink));
    for (int i = 0; i < 2; i++) { // ICON_SMALL, ICON_BIG
        int side = GetSystemMetricsForDpi(i ? SM_CXICON : SM_CXSMICON, GetDpiForWindow(win));
        HICON old = icons[i], icon = LoadImage(GetModuleHandle(NULL), MAKEINTRESOURCE(1),
                                               IMAGE_ICON, side, side, LR_DEFAULTCOLOR);
        if (!icon)
            continue;
        SendMessage(win, WM_SETICON, (WPARAM)i, (LPARAM)icon);
        icons[i] = icon;
        if (old)
            DestroyIcon(old);
    }
}

// (Not with a page: hidden, it is transparent, and as it comes back this would be seen.)
static void paint(void) {
    const UINT how = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX;
    PAINTSTRUCT ps;
    RECT r, needed;
    HDC dc = BeginPaint(win, &ps);
    if (loaded) {
        EndPaint(win, &ps);
        return;
    }
    HFONT font = CreateFont(-px(16), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0,
                            CLEARTYPE_QUALITY, 0, L"Segoe UI");
    HGDIOBJ old = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, INK);
    GetClientRect(win, &r);
    InflateRect(&r, -px(24), -px(16));
    needed = r;
    DrawText(dc, words, -1, &needed, how | DT_CALCRECT);
    r.top += max(0, (r.bottom - needed.bottom) / 2);
    DrawText(dc, words, -1, &r, how);
    SelectObject(dc, old);
    DeleteObject(font);
    EndPaint(win, &ps);
}

// From now on the window is a small one, with a text.
static void say(PCWSTR text) {
    RECT r;
    wcsncpy(words, text, COUNT(words) - 1);
    if (mode != WORDS) {
        savePlace();
        fullScreen(FALSE);
        mode = WORDS;
        ShowWindow(win, SW_SHOWNORMAL);
        GetWindowRect(win, &r);
        r = workArea(&r);
        int w = px(540), h = px(260);
        SetWindowPos(win, NULL, (r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2, w, h,
                     SWP_NOZORDER);
    }
    InvalidateRect(win, NULL, TRUE);
}

// ---- The page, without WebView2

// Where a program is: what Windows has written down, or else the usual folders.
static BOOL find(PCWSTR exe, PCWSTR usual, WCHAR *path) {
    static const PCWSTR roots[] = {L"ProgramFiles(x86)", L"ProgramFiles", L"LOCALAPPDATA"};
    WCHAR name[MAX_PATH];
    swprintf(name, MAX_PATH, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\%ls", exe);
    for (int i = 0; i < 2; i++) {
        DWORD size = MAX_PATH * sizeof(WCHAR);
        if (RegGetValue(i ? HKEY_LOCAL_MACHINE : HKEY_CURRENT_USER, name, NULL, RRF_RT_REG_SZ, NULL,
                        path, &size) != ERROR_SUCCESS)
            continue;
        if (path[0] == L'"') { // (some write it between quotes)
            wmemmove(path, path + 1, wcslen(path));
            path[wcscspn(path, L"\"")] = 0;
        }
        if (GetFileAttributes(path) != INVALID_FILE_ATTRIBUTES)
            return TRUE;
    }
    for (size_t i = 0; i < COUNT(roots); i++) {
        DWORD n = GetEnvironmentVariable(roots[i], name, MAX_PATH);
        if (!n || n + wcslen(usual) >= MAX_PATH)
            continue;
        swprintf(path, MAX_PATH, L"%ls%ls", name, usual);
        if (GetFileAttributes(path) != INVALID_FILE_ATTRIBUTES)
            return TRUE;
    }
    return FALSE;
}

// The page in a window with nothing else. With a folder of its own, this browser is apart from the
// one the person may have open, and its process ends when that window is closed.
static BOOL launch(PCWSTR path) {
    static WCHAR folder[1024], line[2600];
    STARTUPINFO start = {.cb = sizeof(start)};
    PROCESS_INFORMATION p;
    app_folder(folder, COUNT(folder));
    swprintf(line, COUNT(line),
             L"\"%ls\" --app=\"%ls\" --user-data-dir=\"%ls\\Navegador\" --no-first-run"
             L" --no-default-browser-check",
             path, page, folder);
    if (!CreateProcess(path, line, NULL, NULL, FALSE, 0, NULL, NULL, &start, &p)) {
        note(path, HRESULT_FROM_WIN32(GetLastError()));
        return FALSE;
    }
    CloseHandle(p.hThread);
    browser = p.hProcess;
    browserId = p.dwProcessId;
    missing = -1;
    return TRUE;
}

static BOOL CALLBACK its(HWND h, LPARAM found) {
    DWORD id = 0;
    GetWindowThreadProcessId(h, &id);
    if (id != browserId || !IsWindowVisible(h) || GetWindow(h, GW_OWNER))
        return TRUE;
    *(HWND *)found = h;
    return FALSE;
}
static HWND browserWindow(void) {
    HWND h = NULL;
    if (browser)
        EnumWindows(its, (LPARAM)&h);
    return h;
}

// The person closed the browser's window: this ends too. Its process says it, or having no window
// for two seconds, because a browser can stay behind without any. And if it ends without having
// had one, it gave the page to another that was running already.
static void watch(void) {
    if (browserWindow()) {
        if (missing < 0)
            ShowWindow(win, SW_HIDE); // (until now it said that it was opening)
        missing = 0;
    } else if (missing >= 0)
        missing++;
    if (WaitForSingleObject(browser, 0) == WAIT_TIMEOUT && missing < 4)
        return;
    KillTimer(win, WATCH);
    CloseHandle(browser);
    browser = NULL;
    if (missing >= 0)
        DestroyWindow(win);
    else
        say(elsewhere);
}

// Whatever browser the person has. It doesn't say when the page is closed, so this window stays.
static void openAnywhere(void) {
    static WCHAR text[COUNT(words)];
    if ((INT_PTR)ShellExecute(win, L"open", page, NULL, NULL, SW_SHOWNORMAL) > 32) {
        say(elsewhere);
        return;
    }
    swprintf(text, COUNT(text),
             L"No se pudo abrir ningún navegador. Abre en uno esta dirección:\n\n%ls", page);
    say(text);
}

// ---- The page, with WebView2. In C, its answers and its events come to small COM objects. Ours
// are static: there is nothing to count nor to free. And they only answer what they are asked,
// since WebView2 waits for them, and from some it can't be called: the rest is left for the window.

#define CALL(it, what, ...) (it)->lpVtbl->what(it, ##__VA_ARGS__)
#define TRY(it, what, ...) check(L"" #what, CALL(it, what, ##__VA_ARGS__))

static HRESULT ask(void *me, REFIID mine, REFIID wanted, void **out) {
    static const IID unknown = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}}; // IUnknown
    if (!out)
        return E_POINTER;
    *out = IsEqualIID(wanted, mine) || IsEqualIID(wanted, &unknown) ? me : NULL;
    return *out ? S_OK : E_NOINTERFACE;
}
#define HANDLER(name, type, A, B, call)                                                            \
    static HRESULT STDMETHODCALLTYPE name##Ask(type *me, REFIID wanted, void **out) {              \
        return ask(me, &IID_##type, wanted, out);                                                  \
    }                                                                                              \
    static ULONG STDMETHODCALLTYPE name##AddRef(type *me) { return (void)me, 2; }                  \
    static ULONG STDMETHODCALLTYPE name##Release(type *me) { return (void)me, 1; }                 \
    static HRESULT STDMETHODCALLTYPE name##Invoke(type *me, A a, B b) {                            \
        (void)me, (void)a, (void)b;                                                                \
        call;                                                                                      \
        return S_OK;                                                                               \
    }                                                                                              \
    static const type##Vtbl name##Table = {name##Ask, name##AddRef, name##Release, name##Invoke};  \
    static type name##Handler = {&name##Table};

static void trouble(PCWSTR what, HRESULT hr) { post(AGAIN, (WPARAM)hr, (LPARAM)what); }

// Whose an address is: 2, this page's; 1, another of the program's (each pedal's editor has its own
// port); 0, somebody else's. The port is read to its end, because "http://127.0.0.1:48190.com" and
// "http://127.0.0.1:48190@other.com" begin the same.
static int whose(PCWSTR url) {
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
static void outside(LPWSTR url) {
    if (url && (!wcsncmp(url, L"https://", 8) || !wcsncmp(url, L"http://", 7)) &&
        post(OUTSIDE, 0, (LPARAM)url))
        return;
    CoTaskMemFree(url);
}

// Nothing but the program's own pages is ever seen in the window.
static void gate(ICoreWebView2NavigationStartingEventArgs *e, BOOL frame) {
    LPWSTR url = NULL;
    TRY(e, get_Uri, &url);
    BOOL in = url && (frame ? whose(url) || !wcsncmp(url, L"about:", 6) || !wcsncmp(url, L"data:", 5)
                            : whose(url) == 2);
    if (in)
        CoTaskMemFree(url);
    else {
        TRY(e, put_Cancel, TRUE);
        outside(url);
    }
}
HANDLER(starting, ICoreWebView2NavigationStartingEventHandler, ICoreWebView2 *,
        ICoreWebView2NavigationStartingEventArgs *, gate(b, FALSE))
HANDLER(frameStarting, ICoreWebView2NavigationStartingEventHandler, ICoreWebView2 *,
        ICoreWebView2NavigationStartingEventArgs *, gate(b, TRUE))

static void newWindow(ICoreWebView2NewWindowRequestedEventArgs *e) {
    LPWSTR url = NULL;
    TRY(e, put_Handled, TRUE);
    TRY(e, get_Uri, &url);
    outside(url);
}
HANDLER(newWindow, ICoreWebView2NewWindowRequestedEventHandler, ICoreWebView2 *,
        ICoreWebView2NewWindowRequestedEventArgs *, newWindow(b))

// The page is there. It isn't waited for to have everything: that is when its editors do too.
static void arrived(ICoreWebView2ContentLoadingEventArgs *e) {
    BOOL wrong = TRUE;
    TRY(e, get_IsErrorPage, &wrong);
    if (!wrong)
        post(LOADED, 0, 0);
}
HANDLER(arrived, ICoreWebView2ContentLoadingEventHandler, ICoreWebView2 *,
        ICoreWebView2ContentLoadingEventArgs *, arrived(b))

// Once it is there, what fails is only a link: one to the outside, or one that is a file to keep.
static void completed(ICoreWebView2NavigationCompletedEventArgs *e) {
    BOOL ok = FALSE;
    COREWEBVIEW2_WEB_ERROR_STATUS why = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
    TRY(e, get_IsSuccess, &ok);
    TRY(e, get_WebErrorStatus, &why);
    if (!ok && !loaded)
        trouble(L"la página no llegó", (HRESULT)why);
}
HANDLER(completed, ICoreWebView2NavigationCompletedEventHandler, ICoreWebView2 *,
        ICoreWebView2NavigationCompletedEventArgs *, completed(b))

// The person is asked nothing. Our own pages can do what they need: copy and paste, open captures,
// keep several presets, call their server. The rest, and the rest of the pages, can't do anything.
static void permission(ICoreWebView2PermissionRequestedEventArgs *e) {
    ICoreWebView2PermissionRequestedEventArgs3 *e3 = NULL;
    COREWEBVIEW2_PERMISSION_KIND kind = COREWEBVIEW2_PERMISSION_KIND_UNKNOWN_PERMISSION;
    LPWSTR url = NULL;
    TRY(e, get_PermissionKind, &kind);
    TRY(e, get_Uri, &url);
    BOOL yes = url && whose(url) &&
               (kind == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ ||
                kind == COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE ||
                kind == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS ||
                kind == COREWEBVIEW2_PERMISSION_KIND_LOOPBACK_NETWORK);
    CoTaskMemFree(url);
    TRY(e, put_State, yes ? COREWEBVIEW2_PERMISSION_STATE_ALLOW : COREWEBVIEW2_PERMISSION_STATE_DENY);
    // (nor is it written down, for another version to answer something else. An old one can't)
    if (SUCCEEDED(CALL(e, QueryInterface, &IID_ICoreWebView2PermissionRequestedEventArgs3,
                       (void **)&e3))) {
        TRY(e3, put_SavesInProfile, FALSE);
        CALL(e3, Release);
    }
}
HANDLER(permission, ICoreWebView2PermissionRequestedEventHandler, ICoreWebView2 *,
        ICoreWebView2PermissionRequestedEventArgs *, permission(b))

static void failed(ICoreWebView2ProcessFailedEventArgs *e) {
    static COREWEBVIEW2_PROCESS_FAILED_KIND last;
    COREWEBVIEW2_PROCESS_FAILED_KIND kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
    HRESULT hr = CALL(e, get_ProcessFailedKind, &kind);
    if (FAILED(hr) || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED)
        trouble(L"se cerró el proceso de WebView2", hr); // (if it can't even say which, the same)
    else if (kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED ||
             kind == COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED)
        post(RELOAD, 0, 0);
    else if (kind != last) // (the others come back by themselves; one that hangs is told many times)
        note(L"falló un proceso de WebView2", (HRESULT)(last = kind));
}
HANDLER(failed, ICoreWebView2ProcessFailedEventHandler, ICoreWebView2 *,
        ICoreWebView2ProcessFailedEventArgs *, failed(b))

static void fullElement(ICoreWebView2 *from) {
    BOOL on = FALSE;
    TRY(from, get_ContainsFullScreenElement, &on);
    post(ELEMENT, (WPARAM)on, 0);
}
HANDLER(fullElement, ICoreWebView2ContainsFullScreenElementChangedEventHandler, ICoreWebView2 *,
        IUnknown *, fullElement(a))

// The keyboard is the page's; these two keys are the window's. (Held down, they come many times)
static void key(ICoreWebView2AcceleratorKeyPressedEventArgs *e) {
    COREWEBVIEW2_KEY_EVENT_KIND kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_UP;
    COREWEBVIEW2_PHYSICAL_KEY_STATUS status = {0};
    UINT code = 0;
    TRY(e, get_KeyEventKind, &kind);
    TRY(e, get_VirtualKey, &code);
    BOOL f11 = code == VK_F11 && kind == COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
    if (!f11 && (code != VK_F4 || kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN))
        return;
    TRY(e, put_Handled, TRUE);
    TRY(e, get_PhysicalKeyStatus, &status);
    if (!status.WasKeyDown)
        post(f11 ? FULL : WM_CLOSE, 0, 0);
}
HANDLER(key, ICoreWebView2AcceleratorKeyPressedEventHandler, ICoreWebView2Controller *,
        ICoreWebView2AcceleratorKeyPressedEventArgs *, key(b))

// A browser's menu (go back, print...) makes no sense here; to cut and paste a text, it does.
static void menu(ICoreWebView2ContextMenuRequestedEventArgs *e) {
    ICoreWebView2ContextMenuTarget *at = NULL;
    BOOL text = FALSE;
    TRY(e, get_ContextMenuTarget, &at);
    if (at) {
        TRY(at, get_IsEditable, &text);
        CALL(at, Release);
    }
    if (!text)
        TRY(e, put_Handled, TRUE);
}
HANDLER(menu, ICoreWebView2ContextMenuRequestedEventHandler, ICoreWebView2 *,
        ICoreWebView2ContextMenuRequestedEventArgs *, menu(b))

// Off: what a browser has and an app doesn't.
static HRESULT settings(void) {
    ICoreWebView2Settings *any = NULL;
    ICoreWebView2Settings6 *s = NULL;
    HRESULT hr = CALL(web, get_Settings, &any);
    if (FAILED(hr))
        return hr;
    hr = CALL(any, QueryInterface, &IID_ICoreWebView2Settings6, (void **)&s);
    CALL(any, Release);
    if (FAILED(hr))
        return hr;
    const ICoreWebView2Settings6Vtbl *its = s->lpVtbl;
    HRESULT(STDMETHODCALLTYPE *const put[])(ICoreWebView2Settings6 *, BOOL) = {
        its->put_IsStatusBarEnabled,       its->put_AreDevToolsEnabled,
        its->put_IsPasswordAutosaveEnabled, its->put_AreBrowserAcceleratorKeysEnabled,
        its->put_IsGeneralAutofillEnabled, its->put_IsBuiltInErrorPageEnabled,
        its->put_IsZoomControlEnabled,     its->put_IsPinchZoomEnabled,
        its->put_IsSwipeNavigationEnabled, its->put_IsWebMessageEnabled,
        its->put_AreHostObjectsAllowed};
    for (size_t i = 0; i < COUNT(put) && SUCCEEDED(hr); i++)
        hr = put[i](s, FALSE);
    CALL(s, Release);
    return hr;
}

static void focus(void) {
    if (view)
        TRY(view, MoveFocus, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
}
// Minimised, the page is told that nobody sees it: it stops drawing, and that is left for the
// sound. What it is reading from its server goes on arriving; its timers slow down to one a second.
static void fit(void) {
    RECT r;
    BOOL hide = IsIconic(win);
    if (view && hide != hidden) {
        hidden = hide;
        TRY(view, put_IsVisible, !hide);
        if (!hide && GetFocus() == win) // (it came before the page could take it)
            focus();
    }
    if (view && !hide && GetClientRect(win, &r))
        TRY(view, put_Bounds, r);
}

static HRESULT prepare(void) {
    ICoreWebView2Controller2 *view2 = NULL;
    ICoreWebView2_11 *web11 = NULL;
    const COREWEBVIEW2_COLOR paper = {255, GetRValue(PAPER), GetGValue(PAPER), GetBValue(PAPER)};
    EventRegistrationToken t; // (to take a handler away: none is, they go with the page)
    HRESULT hr;
    if (FAILED(hr = CALL(view, get_CoreWebView2, &web)) ||
        FAILED(hr = CALL(view, QueryInterface, &IID_ICoreWebView2Controller2, (void **)&view2)))
        return hr;
    hr = CALL(view2, put_DefaultBackgroundColor, paper);
    CALL(view2, Release);
    if (FAILED(hr) || FAILED(hr = settings()) ||
        FAILED(hr = CALL(web, QueryInterface, &IID_ICoreWebView2_11, (void **)&web11)))
        return hr;
    hr = CALL(web11, add_ContextMenuRequested, &menuHandler, &t);
    CALL(web11, Release);
    if (FAILED(hr) || FAILED(hr = CALL(view, add_AcceleratorKeyPressed, &keyHandler, &t)) ||
        FAILED(hr = CALL(web, add_NavigationStarting, &startingHandler, &t)) ||
        FAILED(hr = CALL(web, add_FrameNavigationStarting, &frameStartingHandler, &t)) ||
        FAILED(hr = CALL(web, add_ContentLoading, &arrivedHandler, &t)) ||
        FAILED(hr = CALL(web, add_NavigationCompleted, &completedHandler, &t)) ||
        FAILED(hr = CALL(web, add_NewWindowRequested, &newWindowHandler, &t)) ||
        FAILED(hr = CALL(web, add_PermissionRequested, &permissionHandler, &t)) ||
        FAILED(hr = CALL(web, add_ProcessFailed, &failedHandler, &t)) ||
        FAILED(hr = CALL(web, add_ContainsFullScreenElementChanged, &fullElementHandler, &t)))
        return hr;
    fit();
    return CALL(web, Navigate, page);
}

static void controllerReady(HRESULT hr, ICoreWebView2Controller *made) {
    if (!win || mode != INSIDE) { // too late: the page is in a browser already, or this is the end
        if (made)
            TRY(made, Close);
        return;
    }
    if (SUCCEEDED(hr) && made) {
        CALL(made, AddRef);
        view = made;
        hidden = FALSE;
        hr = prepare();
    } else if (SUCCEEDED(hr))
        hr = E_POINTER;
    if (FAILED(hr))
        trouble(L"no se pudo preparar la página", hr);
}
HANDLER(controllerReady, ICoreWebView2CreateCoreWebView2ControllerCompletedHandler, HRESULT,
        ICoreWebView2Controller *, controllerReady(a, b))

static void environmentReady(HRESULT hr, ICoreWebView2Environment *made) {
    if (!win || mode != INSIDE)
        return;
    if (SUCCEEDED(hr))
        hr = made ? CALL(made, CreateCoreWebView2Controller, win, &controllerReadyHandler) : E_POINTER;
    if (FAILED(hr))
        trouble(L"WebView2 no arrancó", hr);
}
HANDLER(environmentReady, ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler, HRESULT,
        ICoreWebView2Environment *, environmentReady(a, b))

static void closePage(void) {
    ICoreWebView2Controller *v = view; // (closing it can bring messages, and they look at these)
    ICoreWebView2 *w = web;
    view = NULL;
    web = NULL;
    loaded = 0;
    KillTimer(win, LATE);
    if (w)
        CALL(w, Release);
    if (v) {
        TRY(v, Close);
        CALL(v, Release);
    }
    InvalidateRect(win, NULL, TRUE); // (there is a text to be seen again)
}

static void openInBrowser(PCWSTR why, HRESULT hr) {
    static const struct {
        PCWSTR exe, usual;
    } known[] = {{L"msedge.exe", L"\\Microsoft\\Edge\\Application\\msedge.exe"},
                 {L"chrome.exe", L"\\Google\\Chrome\\Application\\chrome.exe"}};
    WCHAR path[MAX_PATH];
    if (mode != INSIDE)
        return;
    note(why, hr);
    closePage();
    waiting = FALSE;
    for (size_t i = 0; i < COUNT(known); i++)
        if (find(known[i].exe, known[i].usual, path) && launch(path)) {
            app_note(path);
            savePlace();
            fullScreen(FALSE);
            mode = BROWSER;
            SetTimer(win, WATCH, 500, NULL);
            return;
        }
    openAnywhere();
}

static void openPage(void) {
    typedef HRESULT(STDAPICALLTYPE * Version)(PCWSTR, LPWSTR *);
    typedef HRESULT(STDAPICALLTYPE * Create)(
        PCWSTR, PCWSTR, ICoreWebView2EnvironmentOptions *,
        ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler *);
    static Version version;
    static Create create;
    static WCHAR folder[1024 + 16], line[128];
    LPWSTR there = NULL;
    if (!create) {
        // (a way in for whoever sees nothing in the window: some graphics drivers leave it black)
        if (GetAsyncKeyState(VK_SHIFT) < 0) {
            openInBrowser(L"con Mayús", S_OK);
            return;
        }
        // (from the program's folder; never from the one it was started in)
        HMODULE dll = LoadLibraryEx(L"WebView2Loader.dll", NULL, LOAD_LIBRARY_SEARCH_APPLICATION_DIR |
                                                                     LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (dll) {
            version = (Version)(void *)GetProcAddress(
                dll, "GetAvailableCoreWebView2BrowserVersionString");
            create = (Create)(void *)GetProcAddress(
                dll, "CreateCoreWebView2EnvironmentWithOptions");
        }
        if (!version || !create) {
            openInBrowser(L"falta WebView2Loader.dll", HRESULT_FROM_WIN32(GetLastError()));
            return;
        }
    }
    HRESULT hr = version(NULL, &there);
    if (FAILED(hr) || !there) {
        openInBrowser(L"este Windows no tiene WebView2", hr);
        return;
    }
    swprintf(line, COUNT(line), L"WebView2 %.100ls", there);
    CoTaskMemFree(there);
    app_note(line);
    if (!app_may_open(line)) {
        openInBrowser(L"la última vez no llegó a abrirse", S_OK);
        return;
    }
    app_folder(folder, 1024);
    wcscat(folder, L"\\WebView2");
    SetTimer(win, LATE, 15000, NULL);
    hr = create(NULL, folder, NULL, &environmentReadyHandler);
    if (FAILED(hr))
        trouble(L"WebView2 no arrancó", hr);
}

// One more try, of three. A good minute forgives the ones before.
static BOOL more(void) {
    if (loaded && GetTickCount64() - loaded > 60000)
        tries = 0;
    loaded = 0;
    return ++tries <= 3;
}

static void again(PCWSTR what, HRESULT hr) {
    if (mode != INSIDE || waiting)
        return;
    // (E_NOINTERFACE: this WebView2 is too old, and the next time it will be too)
    if (hr == E_NOINTERFACE || !more()) {
        openInBrowser(what, hr);
        return;
    }
    note(what, hr);
    closePage();
    waiting = TRUE;
    SetTimer(win, RETRY, 500, NULL);
}

// The process that draws the page died. WebView2 itself is still there.
static void reload(void) {
    if (!web)
        return;
    if (!more()) {
        openInBrowser(L"la página se cierra sola", E_FAIL);
        return;
    }
    note(L"la página se cerró sola, y se carga otra vez", S_OK);
    loaded = GetTickCount64(); // (what the dead one leaves in its place isn't this one failing)
    SetTimer(win, LATE, 15000, NULL);
    HRESULT hr = CALL(web, Reload);
    if (FAILED(hr))
        again(L"Reload", hr);
}

// ---- The window

static void front(void) {
    HWND h = browserWindow(), to = h ? h : win;
    if (IsIconic(to)) // (another program's, without waiting for it)
        h ? ShowWindowAsync(h, SW_RESTORE) : ShowWindow(win, SW_RESTORE);
    SetForegroundWindow(to);
}

// What the page says about closing has to be seen: closed from the taskbar, the window can be
// minimised, or behind another.
static void show(void) {
    if (mode == INSIDE)
        front();
}

// The X. An editor may have something unsaved, so Rust asks the page; and then it says to quit, to
// wait (the person is reading a question) or to stay. But a page that hangs can't keep the window
// open: with nothing said in three seconds, or with another X, it closes.
static void askToClose(void) {
    static ULONGLONG last;
    ULONGLONG now = GetTickCount64();
    BOOL same = now - last < 500; // (a double click on the X, or Alt+F4 held down)
    last = now;
    if (asking && same)
        return;
    if (asking || !app_close_asked()) {
        DestroyWindow(win);
        return;
    }
    asking = ASKED;
    SetTimer(win, CLOSING, 3000, NULL);
}

static void tick(WPARAM timer) {
    if (timer == WATCH) {
        watch();
        return;
    }
    KillTimer(win, timer); // (the others are for once)
    if (timer == LATE)
        openInBrowser(L"WebView2 no contesta", HRESULT_FROM_WIN32(ERROR_TIMEOUT));
    else if (timer == RETRY && waiting) {
        waiting = FALSE;
        openPage();
    } else if (timer == CLOSING && asking)
        DestroyWindow(win);
    else if (timer == SHOW && asking == READING)
        show();
    else if (timer == DEVICES)
        listMidi();
}

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    static ULONGLONG lastFull;
    RECT r;
    switch (m) {
    case WM_NCCREATE:
        win = h;
        break;
    case WM_GETMINMAXINFO:
        if (win && mode == INSIDE) {
            GetWindowRect(h, &r);
            r = workArea(&r);
            ((MINMAXINFO *)l)->ptMinTrackSize.x = min(px(1000), r.right - r.left);
            ((MINMAXINFO *)l)->ptMinTrackSize.y = min(px(640), r.bottom - r.top);
        }
        return 0;
    case WM_DPICHANGED:
        dress();
        r = *(const RECT *)l;
        if (full)
            cover();
        else
            SetWindowPos(h, NULL, r.left, r.top, r.right - r.left, r.bottom - r.top,
                         SWP_NOZORDER | SWP_NOACTIVATE);
        return 0;
    case WM_DISPLAYCHANGE:
        if (full && !IsIconic(h))
            cover();
        break;
    case WM_SIZE:
        fit();
        return 0;
    case WM_MOVE: // (the page's lists and dialogs are windows of their own)
        if (view)
            TRY(view, NotifyParentWindowPositionChanged);
        return 0;
    case WM_SETFOCUS:
        focus();
        return 0;
    case WM_PAINT:
        paint();
        return 0;
    case WM_KEYDOWN:
        if (w == VK_F11 && !(l & (1 << 30)))
            post(FULL, 0, 0);
        return 0;
    case WM_LBUTTONUP:
        if (mode == WORDS && page[0])
            openAnywhere();
        return 0;
    case WM_TIMER:
        tick(w);
        return 0;
    case MM_MIM_DATA:
        if ((HMIDIIN)w == port)
            app_midi((unsigned)l);
        return 0;
    case WM_DEVICECHANGE:
        if (w == DBT_DEVNODES_CHANGED)
            SetTimer(h, DEVICES, 1500, NULL); // (several come in a row, and it takes a moment)
        return TRUE;

    case FRONT:
        front();
        return 0;
    case FULL: // (the same F11 can come twice)
        if (GetTickCount64() - lastFull < 300)
            return 0;
        lastFull = GetTickCount64();
        byKey = !full;
        fullScreen(byKey);
        return 0;
    case ELEMENT:
        fullScreen(byKey || w);
        return 0;
    case INPUTS:
        listMidi();
        return 0;
    case WAIT: // (it says so before looking, and mostly it quits at once: no need to show it for that)
        KillTimer(h, CLOSING);
        if (asking) {
            asking = READING;
            SetTimer(h, SHOW, 400, NULL);
        }
        return 0;
    case STAY:
        KillTimer(h, CLOSING);
        if (asking)
            show();
        asking = 0;
        return 0;
    case LOADED:
        if (view) {
            KillTimer(h, LATE);
            app_opened();
            loaded = GetTickCount64();
            // (one that died may have been here: its question and its full screen went with it)
            if (asking == READING)
                asking = 0;
            fullScreen(byKey);
            if (GetForegroundWindow() == h)
                focus();
        }
        return 0;
    case RELOAD:
        reload();
        return 0;
    case AGAIN:
        again((PCWSTR)l, (HRESULT)w);
        return 0;
    case OUTSIDE:
        if ((INT_PTR)ShellExecute(h, L"open", (PCWSTR)l, NULL, NULL, SW_SHOWNORMAL) <= 32)
            note(L"no se pudo abrir el navegador", HRESULT_FROM_WIN32(GetLastError()));
        CoTaskMemFree((void *)l);
        return 0;

    case WM_CLOSE:
        askToClose();
        return 0;
    case QUIT:
        DestroyWindow(h);
        return 0;
    case WM_ENDSESSION:
        if (w) { // Windows is closing: there is no time to ask. It would end this at any moment from
            savePlace(); // here on, so better now than in the middle of something
            closeMidi();
            app_end();
            TerminateProcess(GetCurrentProcess(), 0);
        }
        return 0;
    case WM_DESTROY:
        savePlace();
        closeMidi();
        closePage();
        if (browserWindow())
            PostMessage(browserWindow(), WM_CLOSE, 0, 0);
        else if (browser) // (it was still opening, for a page that won't be there)
            TerminateProcess(browser, 0);
        PostQuitMessage(0);
        return 0;
    case WM_NCDESTROY:
        win = NULL;
        break;
    }
    return DefWindowProc(h, m, w, l);
}

// One at a time: a second one brings the first to the front, and ends. But one that is closing has
// no window left and is still saving, so it is waited for: otherwise this one would read the memory
// as it was before.
static BOOL alone(void) {
    HANDLE mine = CreateMutex(NULL, FALSE, className); // (it goes with the program)
    for (int i = 0; i < 100; i++) {
        HWND other = FindWindow(className, NULL);
        if (other) {
            DWORD id = 0;
            GetWindowThreadProcessId(other, &id);
            AllowSetForegroundWindow(id);
            PostMessage(other, FRONT, 0, 0);
            if (IsWindowVisible(other)) { // (the first versions don't know FRONT)
                if (IsIconic(other))
                    ShowWindowAsync(other, SW_RESTORE);
                SetForegroundWindow(other);
            }
            return FALSE;
        }
        if (WaitForSingleObject(mine, 100) != WAIT_TIMEOUT)
            return TRUE;
    }
    MessageBox(NULL, L"JS UltraRig todavía se está cerrando. Espera un momento y ábrelo otra vez.",
               L"JS UltraRig", MB_OK | MB_ICONINFORMATION);
    return FALSE;
}

void window_main(void) {
    MSG m;
    int how;
    // (the manifest says it too, but without a windres there is none)
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!alone())
        return;
    HRESULT com = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    check(L"AppUserModelID", SetCurrentProcessExplicitAppUserModelID(L"JSUltraRig"));
    // (white until there is a page, if not: the setting of the same name comes too late)
    SetEnvironmentVariable(L"WEBVIEW2_DEFAULT_BACKGROUND_COLOR", L"0xFF071819");

    WNDCLASS wc;
    memset(&wc, 0, sizeof(wc));
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandle(NULL);
    wc.lpszClassName = className;
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = CreateSolidBrush(PAPER);
    RegisterClass(&wc);
    RECT r = firstPlace(&how);
    CreateWindowEx(0, className, L"JS UltraRig", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, r.left,
                   r.top, r.right - r.left, r.bottom - r.top, NULL, NULL, wc.hInstance, NULL);
    if (win) {
        dress();
        ShowWindow(win, how == 2 ? SW_SHOWMAXIMIZED : SW_SHOWNORMAL);
        UpdateWindow(win);
        if (!app_url(page, COUNT(page))) {
            say(page);
            page[0] = 0;
        } else if (FAILED(com))
            openInBrowser(L"CoInitializeEx", com);
        else
            openPage();
        listMidi();
        while (GetMessage(&m, NULL, 0, 0) > 0) {
            TranslateMessage(&m);
            DispatchMessage(&m);
        }
    } else
        MessageBox(NULL, L"Windows no pudo abrir la ventana.", L"JS UltraRig", MB_OK | MB_ICONERROR);
    app_end();
    if (SUCCEEDED(com))
        CoUninitialize();
}

// ---- For Rust, from any of its threads: each leaves a message for the window and comes back.

void window_quit(void) { post(QUIT, 0, 0); }
void window_wait(void) { post(WAIT, 0, 0); } // the person is being asked: there is no hurry
void window_stay(void) { post(STAY, 0, 0); } // the person said no
void window_midi_changed(void) { post(INPUTS, 0, 0); }
