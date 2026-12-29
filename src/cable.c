// The cable to a real pedal in Windows, for `app/real.rs`, which knows what to say: its MIDI, and the serial
// port of a Tank's console. (`cable.m` is the same for the Mac.)
#define UNICODE
#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <mmsystem.h>
#include <cfgmgr32.h>
#include <stdint.h>
#include <string.h>
#include <wchar.h>

enum { SERIAL = 1, HEARS = 2, SPEAKS = 4, BUSY = 8 };   // `Cable::open`
enum { ROOMS = 4, BYTES = 1024 };
enum { PATH = DRV_RESERVED + 12 };      // DRV_QUERYDEVICEINTERFACE, which is only in the kit for drivers

void cable_midi(const uint8_t *bytes, size_t n);        // whatever comes by MIDI, from any thread
void card_pedal(char *out, size_t cap);

static const GUID PORTS = {0x86e0d1e0, 0x8089, 0x11d0, {0x9c, 0xe4, 0x08, 0x00, 0x3e, 0x30, 0x1f, 0x73}};
static HANDLE port = INVALID_HANDLE_VALUE;
static HMIDIIN in;
static HMIDIOUT out;
static MIDIHDR rooms[ROOMS];    // where Windows leaves the long messages
static char page[ROOMS][BYTES];

static BOOL has(const WCHAR *text, const WCHAR *what)
{
    for (; *text; text++)
        if (!_wcsnicmp(text, what, wcslen(what)))
            return TRUE;
    return FALSE;
}

// Whether a MIDI port is the pedal's: by its maker, as its card is known, or by its name, which is its card's. (A
// Cube Baby says nothing of UltraRig in its name, and the newest Windows nothing of the maker in the path.)
static BOOL its(const WCHAR *path, const WCHAR *name, const WCHAR *card)
{
    return has(path, L"vid_3654") || has(path, L"vid_301a") || has(name, L"ultrarig") || (*card && has(name, card));
}

static void CALLBACK heard(HMIDIIN from, UINT what, DWORD_PTR nothing, DWORD_PTR a, DWORD_PTR b)
{
    (void)nothing, (void)b;
    if (what == MIM_DATA) {
        const uint8_t m[] = {a & 0xff, a >> 8 & 0xff, a >> 16 & 0xff};
        cable_midi(m, sizeof m);
    } else if ((what == MIM_LONGDATA || what == MIM_LONGERROR) && in) {     // (none: it is being closed, and gives them back)
        cable_midi((const uint8_t *)((MIDIHDR *)a)->lpData, ((MIDIHDR *)a)->dwBytesRecorded);
        midiInAddBuffer(from, (MIDIHDR *)a, sizeof(MIDIHDR));
    }
}

static int serial(void)
{
    static WCHAR all[8192];
    int is = 0;
    if (CM_Get_Device_Interface_ListW((GUID *)&PORTS, NULL, all, 8192, CM_GET_DEVICE_INTERFACE_LIST_PRESENT))
        return 0;
    for (const WCHAR *w = all; *w && !(is & SERIAL); w += wcslen(w) + 1) {
        if (!has(w, L"vid_3654"))
            continue;
        port = CreateFileW(w, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        is |= port != INVALID_HANDLE_VALUE ? SERIAL : GetLastError() == ERROR_ACCESS_DENIED ? BUSY : 0;
    }
    if (is & SERIAL) {
        // (a read brings what there is, or waits this long for something)
        COMMTIMEOUTS times = {MAXDWORD, MAXDWORD, 20, 0, 500};
        DCB how = {.DCBlength = sizeof how};
        GetCommState(port, &how);
        how.BaudRate = 115200;
        how.ByteSize = 8;
        how.Parity = NOPARITY;
        how.StopBits = ONESTOPBIT;
        how.fBinary = TRUE;
        how.fNull = how.fOutX = how.fInX = how.fOutxCtsFlow = how.fOutxDsrFlow = FALSE;
        how.fDtrControl = DTR_CONTROL_ENABLE;
        how.fRtsControl = RTS_CONTROL_ENABLE;
        SetCommState(port, &how);
        SetCommTimeouts(port, &times);
        PurgeComm(port, PURGE_RXCLEAR | PURGE_TXCLEAR);
    }
    return is;
}

void cable_close(void)
{
    if (port != INVALID_HANDLE_VALUE)
        CloseHandle(port);
    HMIDIIN was = in;
    in = NULL;
    if (was) {
        midiInReset(was);
        for (int i = 0; i < ROOMS; i++)
            midiInUnprepareHeader(was, &rooms[i], sizeof *rooms);
        midiInClose(was);
    }
    if (out)
        midiOutClose(out);
    port = INVALID_HANDLE_VALUE;
    out = NULL;
}

int cable_open(void)
{
    char called[256];
    WCHAR name[256] = L"", path[512];
    cable_close();
    int is = serial();
    card_pedal(called, sizeof called);
    MultiByteToWideChar(CP_UTF8, 0, called, -1, name, 256);
    const WCHAR *card = name + wcsspn(name, L"0123456789");     // (without the number of «2- USB2.0 Device»)
    card = card > name && !wcsncmp(card, L"- ", 2) ? card + 2 : name;
    for (UINT i = 0, n = midiInGetNumDevs(); i < n && !in; i++) {
        MIDIINCAPSW c;
        *path = 0;
        midiInMessage((HMIDIIN)(UINT_PTR)i, PATH, (DWORD_PTR)path, sizeof path);
        if (midiInGetDevCapsW(i, &c, sizeof c) || !its(path, c.szPname, card))
            continue;
        if (midiInOpen(&in, i, (DWORD_PTR)heard, 0, CALLBACK_FUNCTION)) {
            in = NULL;
            is |= BUSY;
        }
    }
    for (UINT i = 0, n = midiOutGetNumDevs(); i < n && !out; i++) {
        MIDIOUTCAPSW c;
        *path = 0;
        midiOutMessage((HMIDIOUT)(UINT_PTR)i, PATH, (DWORD_PTR)path, sizeof path);
        if (midiOutGetDevCapsW(i, &c, sizeof c) || !its(path, c.szPname, card))
            continue;
        if (midiOutOpen(&out, i, 0, 0, CALLBACK_NULL)) {
            out = NULL;
            is |= is & SERIAL ? 0 : BUSY;       // (one with a serial port isn't told anything by this one)
        }
    }
    if (in) {
        for (int i = 0; i < ROOMS; i++) {
            rooms[i] = (MIDIHDR){.lpData = page[i], .dwBufferLength = BYTES};
            midiInPrepareHeader(in, &rooms[i], sizeof *rooms);
            midiInAddBuffer(in, &rooms[i], sizeof *rooms);
        }
        midiInStart(in);
    }
    return is | (in ? HEARS : 0) | (out ? SPEAKS : 0);
}

// To its console: by the serial port, or else a whole long message. 0: it didn't get there.
int cable_send(const uint8_t *bytes, size_t n)
{
    DWORD sent = 0;
    if (port != INVALID_HANDLE_VALUE)
        return WriteFile(port, bytes, (DWORD)n, &sent, NULL) && sent == n;
    MIDIHDR m = {.lpData = (char *)bytes, .dwBufferLength = (DWORD)n};
    if (!out || midiOutPrepareHeader(out, &m, sizeof m))
        return 0;
    BOOL well = !midiOutLongMsg(out, &m, sizeof m);
    for (int i = 0; well && i < 500 && !(m.dwFlags & MHDR_DONE); i++)
        Sleep(1);
    if (well && !(m.dwFlags & MHDR_DONE))
        midiOutReset(out);      // (it is given back whatever happens)
    midiOutUnprepareHeader(out, &m, sizeof m);
    return well;
}

// What the serial port has, or gets in a moment. -1: it isn't there any more.
int cable_read(uint8_t *to, size_t cap)
{
    DWORD n = 0;
    return ReadFile(port, to, (DWORD)cap, &n, NULL) ? (int)n : -1;
}

// ---- What `app/units.rs` says to a multi-effects of somebody's, by its own cable

enum { NAMED = 3 * MAXPNAMELEN + 2 };   // (what a name takes in UTF-8, at most, and more)

// What the output `i` is called, in UTF-8. FALSE: it has just gone.
static BOOL name_of(UINT i, char *to)
{
    MIDIOUTCAPSW c;
    if (midiOutGetDevCapsW(i, &c, sizeof c))
        return FALSE;
    c.szPname[MAXPNAMELEN - 1] = 0;     // (its driver wrote it)
    return WideCharToMultiByte(CP_UTF8, 0, c.szPname, -1, to, NAMED, NULL, NULL) > 0;
}

// The outputs there are now, a name per line.
void cable_outs(char *to, size_t cap)
{
    size_t at = 0;
    for (UINT i = 0, n = midiOutGetNumDevs(); i < n && at + NAMED < cap; i++) {
        if (name_of(i, to + at)) {
            at += strlen(to + at);
            to[at++] = '\n';
        }
    }
    if (cap)
        to[at] = 0;
}

// Tells the output with that name a message. 0: there is none. 1: it went. 2: it couldn't go.
int cable_tell(const char *name, const uint8_t *bytes, size_t n)
{
    char it[NAMED];
    for (UINT i = 0, all = midiOutGetNumDevs(); i < all; i++) {
        if (!name_of(i, it) || strcmp(it, name))
            continue;
        HMIDIOUT its;
        if (midiOutOpen(&its, i, 0, 0, CALLBACK_NULL))
            return 2;       // (another program has it)
        DWORD message = 0;
        memcpy(&message, bytes, n < 3 ? n : 3);
        BOOL went = !midiOutShortMsg(its, message);
        Sleep(50);          // (before it is closed)
        midiOutClose(its);
        return went ? 1 : 2;
    }
    return 0;
}
