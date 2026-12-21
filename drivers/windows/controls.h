#pragma once
#include <ntifs.h>
#include <wdf.h>
#include <kbdmou.h>

// Only the Rust policy knows how to interpret the opaque state. Its size
// and the two wire structure sizes are asserted when compiling that code.
typedef struct {
    ULONGLONG storage[132];
} US_STATE;
C_ASSERT(sizeof(US_STATE) == 1056);

#define US_CONTROL CTL_CODE(0x83b5, 0x800, METHOD_BUFFERED, FILE_READ_DATA | FILE_WRITE_DATA)
#define US_REQUEST_BYTES 20
#define US_REPLY_BYTES 1048

ULONG us_source(const WCHAR *ids, ULONG words, ULONG wheel);
VOID us_reset(US_STATE *state);
VOID us_close(US_STATE *state);
ULONG us_exchange(US_STATE *state, ULONG source, ULONG ioctl, PVOID buffer,
                  SIZE_T input, SIZE_T output, ULONGLONG now);
ULONG us_button(US_STATE *state, ULONG source, USHORT make, USHORT flags, ULONGLONG now);
ULONG us_wheel(US_STATE *state, ULONG source, USHORT flags, SHORT delta, ULONGLONG now);

typedef struct {
    ULONG Source;
    BOOLEAN Wheel;
    BOOLEAN Powered;
    BOOLEAN Connected;
    CONNECT_DATA Parent;
    WDFFILEOBJECT Owner;
    KSPIN_LOCK Lock;
    US_STATE State;
} US_DEVICE;
WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(US_DEVICE, UsDevice)

NTSTATUS UsCreateChannel(WDFDEVICE parent);
