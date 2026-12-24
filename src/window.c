#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdlib.h>
#include <commdlg.h>
#include <mmsystem.h>
#include <process.h>
#include <stdio.h>
#include <wchar.h>
extern void execute(int, const WCHAR *, size_t, int, int, int, WCHAR *, size_t);
static HWND win, report, driver, channel, frames, midi, live, run, stop, probe, bench, compare, dry, pair;
static HFONT font, title, small;
static HBRUSH paper;
static HMIDIIN port;
static wchar_t path[65536], reply[8192];
static size_t pathLength;
static int busy, dev, ch, block, task;
static const int sizes[] = {0, 32, 64, 128, 256, 512, 1024};
static HWND add(PCWSTR cls, PCWSTR text, int id, int x, int y, int w, int h, DWORD style, HFONT f) {
    HWND item = CreateWindowEx(0, cls, text, WS_CHILD | WS_VISIBLE | style, x, y, w, h, win,
                               (HMENU)(INT_PTR)id, GetModuleHandle(NULL), NULL);
    SendMessage(item, WM_SETFONT, (WPARAM)f, TRUE);
    return item;
}
static HWND label(PCWSTR s, int x, int y, int w) {
    return add(L"STATIC", s, 0, x, y, w, 24, SS_LEFT, small);
}
static HWND button(PCWSTR s, int id, int x, int y, int w) {
    return add(L"BUTTON", s, id, x, y, w, 33, WS_TABSTOP, font);
}
static HWND combo(int x, int y, int w) {
    return add(L"COMBOBOX", L"", 0, x, y, w, 285, CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP, font);
}
static void option(HWND h, PCWSTR s) { SendMessage(h, CB_ADDSTRING, 0, (LPARAM)s); }
static int selected(HWND h) { return (int)SendMessage(h, CB_GETCURSEL, 0, 0); }
static void show(PCWSTR text) {
    int n = GetWindowTextLength(report);
    if (n > 30000)
        SetWindowText(report, L"");
    SendMessage(report, EM_SETSEL, (WPARAM)32000, (LPARAM)32000);
    SendMessage(report, EM_REPLACESEL, FALSE, (LPARAM)text);
    SendMessage(report, EM_REPLACESEL, FALSE, (LPARAM)L"\r\n\r\n");
    SendMessage(report, EM_SCROLLCARET, 0, 0);
}
static void state(int b) {
    busy = b;
    EnableWindow(probe, !b);
    EnableWindow(compare, !b);
    EnableWindow(bench, !b);
    EnableWindow(run, !b && selected(driver) >= 0);
    EnableWindow(stop, b && (task == 1 || task == 3 || task == 6));
    EnableWindow(dry, !b && selected(driver)>=0);
    EnableWindow(pair,!b);
    EnableWindow(driver, !b);
    EnableWindow(frames, !b);
    EnableWindow(channel, !b);
}
static unsigned __stdcall worker(void *unused) {
    (void)unused;
    execute(task, path, pathLength, dev, ch, block, reply, 8192);
    PostMessage(win, WM_APP + 5, 0, 0);
    return 0;
}
static void begin(int op) {
    if (busy)
        return;
    task = op;
    dev = selected(driver);
    ch = selected(channel) + (op == 6 ? 256 * selected(pair) : 0);
    int ix = selected(frames);
    block = ix < 0 ? 0 : sizes[ix];
    state(1);
    if (op == 1 || op == 3 || op == 6) {
        WCHAR dummy[2];
        execute(5, NULL, 0, 0, 0, 0, dummy, 2);
        if (op == 1) show(L"Ejecutando pruebas de arranque en memoria. Pulsa Parar para cancelar.");
    }
    if (op == 6) show(L"Monitor seco sin efectos · 30 segundos · Parar o MIDI CC 120 para silenciar.");
    if (op == 3)
        show(L"ASIO   /   Toca durante cinco segundos. Midiendo nivel y tiempos de entrada.");
    uintptr_t thread = _beginthreadex(NULL, 8388608, worker, NULL, 0, NULL);
    if (thread)
        CloseHandle((HANDLE)thread);
    else {
        show(L"No se pudo abrir el hilo.");
        state(0);
    }
}
static void cancel(void) {
    WCHAR dummy[2];
    execute(4, NULL, 0, 0, 0, 0, dummy, 2);
}
static void closeMidi(void) {
    if (port) {
        midiInStop(port);
        midiInReset(port);
        midiInClose(port);
        port = NULL;
    }
}
static void init(void) {
    font = CreateFont(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                      L"Segoe UI");
    title = CreateFont(-27, 0, 0, 0, 650, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                       L"Segoe UI");
    small = CreateFont(-14, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0,
                       L"Segoe UI");
    add(L"STATIC", L"JS UltraRig Virtual", 0, 24, 16, 380, 40, 0, title);
    label(L"LABORATORIO   /   0.3.0    ·    WINDOWS x64", 423, 25, 308);
    label(L"Pruebas de compatibilidad   ·   Sin audio procesado    /    Tank-G V2   ·   Alpha 14.1",
          24, 59, 675);
    bench = button(L"Núcleo y DMA", 10, 24, 89, 140);
    probe = button(L"Abrir .fwsc o .bin…", 11, 174, 89, 166);
    compare = button(L"Comparar V099", 15, 350, 89, 155);
    button(L"Guardar informe…", 12, 515, 89, 181);
    label(L"Controlador ASIO", 24, 143, 265);
    label(L"Entrada", 310, 143, 87);
    label(L"Búfer", 407, 143, 104);
    driver = combo(24, 165, 274);
    channel = combo(310, 165, 84);
    frames = combo(407, 165, 101);
    WCHAR list[8192], s[64], *ctx = NULL;
    execute(2, NULL, 0, 0, 0, 0, list, 8192);
    for (WCHAR *p = wcstok_s(list, L"\r\n", &ctx); p; p = wcstok_s(NULL, L"\r\n", &ctx))
        option(driver, p);
    if (SendMessage(driver, CB_GETCOUNT, 0, 0) == 0) {
        label(L"No se detectó ASIO de 64 bits.", 24, 198, 278);
    }
    SendMessage(driver, CB_SETCURSEL, 0, 0);
    for (int i = 1; i <= 32; i++) {
        swprintf(s, 64, L"%d", i);
        option(channel, s);
    }
    SendMessage(channel, CB_SETCURSEL, 0, 0);
    option(frames, L"Driver");
    for (int i = 1; i < 7; i++) {
        swprintf(s, 64, L"%d", sizes[i]);
        option(frames, s);
    }
    SendMessage(frames, CB_SETCURSEL, 0, 0);
    run = button(L"Medir", 13, 520, 161, 83);
    stop = button(L"Parar", 14, 613, 161, 83);
    label(L"Salidas",310,204,77);
    pair=combo(380,201,128);
    for(int i=1;i<=31;i+=2){swprintf(s,64,L"%d / %d",i,i+1);option(pair,s);}
    SendMessage(pair,CB_SETCURSEL,0,0);
    dry=button(L"Monitor seco",16,520,199,176);
    label(L"Entrada MIDI    /    monitor de mensajes", 24, 228, 366);
    midi = combo(24, 253, 273);
    option(midi, L"Desconectado");
    for (UINT i = 0; i < midiInGetNumDevs(); i++) {
        MIDIINCAPS mc = {0};
        midiInGetDevCaps(i, &mc, sizeof(mc));
        option(midi, mc.szPname);
    }
    SendMessage(midi, CB_SETCURSEL, 0, 0);
    live = label(L"Sin mensajes", 311, 257, 380);
    label(L"Registro de diagnóstico", 24, 298, 380);
    report = add(L"EDIT", L"", 0, 24, 323, 672, 248,
                 ES_MULTILINE | WS_VSCROLL | ES_AUTOVSCROLL | ES_READONLY | WS_TABSTOP | WS_BORDER,
                 font);
    SendMessage(report, EM_LIMITTEXT, 64000, 0);
    WCHAR cpu[180] = L"Procesador sin identificar";
    DWORD len = sizeof(cpu);
    RegGetValue(HKEY_LOCAL_MACHINE, L"HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0",
                L"ProcessorNameString", RRF_RT_REG_SZ, NULL, cpu, &len);
    MEMORYSTATUSEX mem = {0};
    mem.dwLength = sizeof(mem);
    GlobalMemoryStatusEx(&mem);
    WCHAR host[380];
    swprintf(host, 380,
             L"%ls   ·   %.1f GiB de RAM total\r\nComparar V099 requiere el .bin de Alpha 14.1 y el .fwsc "
             L"de fábrica de la Tank-G V2.",
             cpu, (double)mem.ullTotalPhys / 1073741824.);
    show(host);
    state(0);
}
static void fileDialog(int mode) {
    const int save = mode == 1;
    WCHAR file[32768] = L"";
    OPENFILENAME of = {0};
    of.lStructSize = sizeof(of);
    of.hwndOwner = win;
    of.lpstrFile = file;
    of.nMaxFile = 32768;
    of.Flags =
        OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | (save ? OFN_OVERWRITEPROMPT : OFN_FILEMUSTEXIST);
    if (!save) {
        of.lpstrFilter = mode == 2 ? L"UltraRig (*.bin)\0*.bin\0\0"
                                  : L"Firmware (*.fwsc, *.bin)\0*.fwsc;*.bin\0\0";
        of.lpstrTitle = mode == 2 ? L"1 de 2 · UltraRig Alpha 14.1 V2 (a141pub_g_app.bin)"
                                 : L"Abrir FM-1 V015, Tank-G V099 o UltraRig Alpha 14.1";
        if (!GetOpenFileName(&of))
            return;
        wcscpy(path, file);
        pathLength = wcslen(path);
        if (mode == 2) {
            file[0] = 0;
            of.lpstrTitle = L"2 de 2 · Firmware oficial de la Tank-G V2 (TANK-Gv2.fwsc V099)";
            of.lpstrFilter = L"M-VAVE (*.fwsc)\0*.fwsc\0\0";
            if (!GetOpenFileName(&of))
                return;
            // Two NUL-separated UTF-16 paths. Each dialog allows 32767 characters.
            wcscpy(path + pathLength + 1, file);
            pathLength += 1 + wcslen(file);
        }
        begin(1);
        return;
    }
    wcscpy(file, L"JSUltraRig-informe.txt");
    of.lpstrDefExt = L"txt";
    of.lpstrFilter = L"Texto UTF-8\0*.txt\0\0";
    if (GetSaveFileName(&of)) {
        const WCHAR *ext = wcsrchr(file, L'.');
        if (!ext || _wcsicmp(ext, L".txt")) {
            show(L"Guarda el informe con la extensión .txt.");
            return;
        }
        int n = GetWindowTextLength(report) + 1;
        WCHAR *buf = calloc(n, sizeof(WCHAR));
        if (!buf)
            return;
        GetWindowText(report, buf, n);
        int size = WideCharToMultiByte(CP_UTF8, 0, buf, -1, NULL, 0, NULL, NULL);
        char *bytes = malloc(size);
        if (bytes) {
            WideCharToMultiByte(CP_UTF8, 0, buf, -1, bytes, size, NULL, NULL);
            FILE *f = _wfopen(file, L"wb");
            if (f) {
                int fail = fwrite(bytes, 1, size - 1, f) != (size_t)size - 1;
                if (fclose(f) || fail)
                    show(L"Error al escribir el informe.");
                else
                    show(L"Informe guardado.");
            } else
                show(L"Error al abrir el archivo.");
            free(bytes);
        }
        free(buf);
    }
}
static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_CREATE:
        win = h;
        init();
        return 0;
    case WM_CTLCOLORSTATIC:
        SetTextColor((HDC)w, RGB(23, 57, 68));
        SetBkColor((HDC)w, RGB(242, 247, 247));
        return (LRESULT)paper;
    case WM_APP + 5:
        show(reply);
        state(0);
        return 0;
    case MM_MIM_DATA:
        if ((HMIDIIN)w == port) {
            WCHAR t[180];
            unsigned status = l & 255, a = (l >> 8) & 127, b = (l >> 16) & 127;
            if (busy && task==6 && (status >> 4)==11 && a==120) cancel();
            if (status >= 0x80 && status < 0xf0) {
                swprintf(t, 180, L"Canal %u    ·    %ls    %u    /    %u", 1 + (status & 15),
                         (status >> 4) == 11   ? L"CC"
                         : (status >> 4) == 12 ? L"Programa"
                                               : L"MIDI",
                         a, b);
                SetWindowText(live, t);
            }
        }
        return 0;
    case WM_COMMAND:
        if ((HWND)l == midi && HIWORD(w) == CBN_SELCHANGE) {
            closeMidi();
            int i = selected(midi) - 1;
            SetWindowText(live, L"Sin mensajes");
            if (i >= 0 && (midiInOpen(&port, i, (DWORD_PTR)h, 0, CALLBACK_WINDOW) != 0 ||
                           midiInStart(port) != 0)) {
                closeMidi();
                show(L"No se pudo abrir la entrada MIDI.");
            }
            return 0;
        }
        switch (LOWORD(w)) {
        case 10:
            begin(0);
            break;
        case 11:
            if (!busy)
                fileDialog(0);
            break;
        case 15:
            if (!busy)
                fileDialog(2);
            break;
        case 12:
            fileDialog(1);
            break;
        case 13:
            begin(3);
            break;
        case 16:
            if (!busy && MessageBox(h,L"Se enviará la entrada a ambas salidas elegidas durante 30 segundos, sin efectos. Baja el volumen, usa auriculares y desactiva el monitoreo directo. Evita entradas de retorno. ¿Continuar?",L"Monitor seco a -18 dB",MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2)==IDYES)
                begin(6);
            break;
        case 14:
            cancel();
            break;
        }
        return 0;
    case WM_CLOSE:
        if (busy) {
            cancel();
            show(L"Espera a que termine la prueba antes de cerrar.");
            return 0;
        }
        DestroyWindow(h);
        return 0;
    case WM_DESTROY:
        closeMidi();
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProc(h, m, w, l);
}
void panel_main(void) {
    WNDCLASS wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandle(NULL);
    wc.lpszClassName = L"JSUltraRigVirtualLab";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = paper = CreateSolidBrush(RGB(242, 247, 247));
    RegisterClass(&wc);
    DWORD style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    RECT rect = {0, 0, 720, 596};
    AdjustWindowRect(&rect, style, FALSE);
    HWND h = CreateWindow(wc.lpszClassName, L"JS UltraRig Virtual   /   Diagnóstico", style,
                          CW_USEDEFAULT, CW_USEDEFAULT, rect.right - rect.left,
                          rect.bottom - rect.top, NULL, NULL, wc.hInstance, NULL);
    if (!h)
        return;
    ShowWindow(h, SW_SHOWNORMAL);
    MSG msg;
    while (GetMessage(&msg, NULL, 0, 0) > 0) {
        if (!IsDialogMessage(h, &msg)) {
            TranslateMessage(&msg);
            DispatchMessage(&msg);
        }
    }
    DeleteObject(font);
    DeleteObject(small);
    DeleteObject(title);
    DeleteObject(paper);
}
