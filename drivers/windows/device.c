// Device-specific KMDF upper filter. Only attach to the exact HID
// collections in the extension INF, with an independent match in Rust.
#include "controls.h"
#include <initguid.h>
#include <devguid.h>
#include <devpkey.h>

DRIVER_INITIALIZE DriverEntry;
static EVT_WDF_DRIVER_DEVICE_ADD UsAdd;
static EVT_WDF_IO_QUEUE_IO_INTERNAL_DEVICE_CONTROL UsInternal;
static EVT_WDF_REQUEST_COMPLETION_ROUTINE UsConnected;
static EVT_WDF_DEVICE_D0_ENTRY UsStart;
static EVT_WDF_DEVICE_D0_EXIT UsStop;

NTSTATUS DriverEntry(PDRIVER_OBJECT driver, PUNICODE_STRING registry)
{
    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, UsAdd);
    return WdfDriverCreate(driver, registry, WDF_NO_OBJECT_ATTRIBUTES, &config, WDF_NO_HANDLE);
}

static ULONG UsIdentify(PWDFDEVICE_INIT init, BOOLEAN *wheel)
{
    GUID cls;
    ULONG size = 0;
    WCHAR ids[1024];
    WDF_DEVICE_PROPERTY_DATA property;
    DEVPROPTYPE kind;
    WDF_DEVICE_PROPERTY_DATA_INIT(&property, &DEVPKEY_Device_ClassGuid);
    NTSTATUS status = WdfFdoInitQueryPropertyEx(init, &property, sizeof(cls), &cls, &size, &kind);
    if (!NT_SUCCESS(status) || kind != DEVPROP_TYPE_GUID || size != sizeof(cls)) return 0;
    *wheel = IsEqualGUID(&cls, &GUID_DEVCLASS_MOUSE);
    if (!*wheel && !IsEqualGUID(&cls, &GUID_DEVCLASS_KEYBOARD)) return 0;
    status = WdfFdoInitQueryProperty(init, DevicePropertyHardwareID, sizeof(ids), ids, &size);
    if (!NT_SUCCESS(status) || size > sizeof(ids) || size % sizeof(WCHAR) != 0) return 0;
    return us_source(ids, size / sizeof(WCHAR), *wheel);
}

_Use_decl_annotations_
static NTSTATUS UsAdd(WDFDRIVER driver, PWDFDEVICE_INIT init)
{
    UNREFERENCED_PARAMETER(driver);
    WdfFdoInitSetFilter(init);
    BOOLEAN wheel = FALSE;
    ULONG source = UsIdentify(init, &wheel);
    if (!source) return STATUS_SUCCESS;

    WDF_PNPPOWER_EVENT_CALLBACKS power;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&power);
    power.EvtDeviceD0Entry = UsStart;
    power.EvtDeviceD0Exit = UsStop;
    WdfDeviceInitSetPnpPowerEventCallbacks(init, &power);

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, US_DEVICE);
    WDFDEVICE device;
    NTSTATUS status = WdfDeviceCreate(&init, &attributes, &device);
    if (!NT_SUCCESS(status)) return status;
    US_DEVICE *self = UsDevice(device);
    KeInitializeSpinLock(&self->Lock);
    self->Source = source;
    self->Wheel = wheel;
    us_reset(&self->State);

    // Only CONNECT for the verified collection is of interest. All other
    // request types retain the framework's default filter forwarding.
    WDF_IO_QUEUE_CONFIG queue;
    WDF_IO_QUEUE_CONFIG_INIT_DEFAULT_QUEUE(&queue, WdfIoQueueDispatchParallel);
    queue.PowerManaged = WdfFalse;
    queue.EvtIoInternalDeviceControl = UsInternal;
    status = WdfIoQueueCreate(device, &queue, WDF_NO_OBJECT_ATTRIBUTES, WDF_NO_HANDLE);
    if (!NT_SUCCESS(status)) return status;
    return UsCreateChannel(device);
}

_Use_decl_annotations_
static NTSTATUS UsStart(WDFDEVICE device, WDF_POWER_DEVICE_STATE previous)
{
    UNREFERENCED_PARAMETER(previous);
    US_DEVICE *self = UsDevice(device);
    KIRQL irql;
    KeAcquireSpinLock(&self->Lock, &irql);
    self->Powered = TRUE;
    KeReleaseSpinLock(&self->Lock, irql);
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
static NTSTATUS UsStop(WDFDEVICE device, WDF_POWER_DEVICE_STATE next)
{
    UNREFERENCED_PARAMETER(next);
    US_DEVICE *self = UsDevice(device);
    KIRQL irql;
    KeAcquireSpinLock(&self->Lock, &irql);
    self->Powered = FALSE;
    self->Owner = NULL;
    us_reset(&self->State);
    KeReleaseSpinLock(&self->Lock, irql);
    return STATUS_SUCCESS;
}

// Forward unselected input immediately. Limit each decision to one record
// so backpressure in the class queue cannot replay an accepted transition.
static VOID UsAccessory(PVOID device, PVOID first, PVOID last, PVOID count)
{
    US_DEVICE *self = UsDevice(WdfWdmDeviceGetWdfDeviceHandle((PDEVICE_OBJECT)device));
    PSERVICE_CALLBACK_ROUTINE forward = (PSERVICE_CALLBACK_ROUTINE)self->Parent.ClassService;
    ULONG stride = self->Wheel ? sizeof(MOUSE_INPUT_DATA) : sizeof(KEYBOARD_INPUT_DATA);
    PUCHAR item = first;
    PULONG consumed = count;
    *consumed = 0;
    while (item < (PUCHAR)last) {
        BOOLEAN taken = FALSE;
        KIRQL irql;
        KeAcquireSpinLock(&self->Lock, &irql);
        if (self->Powered && self->Connected) {
            if (self->Wheel) {
                MOUSE_INPUT_DATA *p = (MOUSE_INPUT_DATA *)item;
                if (p->UnitId != 0xabcd) {
                    USHORT mask = (USHORT)us_wheel(&self->State, self->Source, p->ButtonFlags,
                                                    (SHORT)p->ButtonData, KeQueryInterruptTime());
                    if (mask != 0) {
                        // Preserve all unrelated data. If the class queue is
                        // full it can retry the remaining flags without
                        // firing the remapped turn a second time.
                        p->ButtonFlags &= (USHORT)~mask;
                        if (mask & MOUSE_WHEEL) p->ButtonData = 0;
                        taken = p->ButtonFlags == 0 && p->LastX == 0 && p->LastY == 0 &&
                                (p->Flags & ~MOUSE_MOVE_NOCOALESCE) == 0;
                    }
                }
            } else {
                const KEYBOARD_INPUT_DATA *p = (const KEYBOARD_INPUT_DATA *)item;
                if (p->UnitId != 0xabcd) {
                    taken = us_button(&self->State, self->Source, p->MakeCode,
                                      p->Flags, KeQueryInterruptTime()) != 0;
                }
            }
        }
        KeReleaseSpinLock(&self->Lock, irql);
        if (!taken) {
            ULONG accepted = 0;
            forward(self->Parent.ClassDeviceObject, item, item + stride, &accepted);
            if (!accepted) break;
        }
        ++*consumed;
        item += stride;
    }
}

static VOID UsSetConnected(US_DEVICE *self, NTSTATUS status, PCONNECT_DATA original)
{
    KIRQL irql;
    KeAcquireSpinLock(&self->Lock, &irql);
    self->Connected = NT_SUCCESS(status);
    if (!self->Connected) {
        *original = self->Parent;
        RtlZeroMemory(&self->Parent, sizeof(self->Parent));
        self->Owner = NULL;
        us_reset(&self->State);
    }
    KeReleaseSpinLock(&self->Lock, irql);
}

_Use_decl_annotations_
static VOID UsConnected(WDFREQUEST request, WDFIOTARGET target,
                        PWDF_REQUEST_COMPLETION_PARAMS info, WDFCONTEXT original)
{
    UsSetConnected(UsDevice(WdfIoTargetGetDevice(target)), info->IoStatus.Status, original);
    WdfRequestCompleteWithInformation(request, info->IoStatus.Status, info->IoStatus.Information);
}

_Use_decl_annotations_
static VOID UsInternal(WDFQUEUE queue, WDFREQUEST request, size_t output, size_t input, ULONG code)
{
    UNREFERENCED_PARAMETER(output);
    UNREFERENCED_PARAMETER(input);
    WDFDEVICE device = WdfIoQueueGetDevice(queue);
    US_DEVICE *self = UsDevice(device);
    ULONG expected = self->Wheel ? IOCTL_INTERNAL_MOUSE_CONNECT : IOCTL_INTERNAL_KEYBOARD_CONNECT;
    if (code != expected) {
        WDF_REQUEST_SEND_OPTIONS options;
        WDF_REQUEST_SEND_OPTIONS_INIT(&options, WDF_REQUEST_SEND_OPTION_SEND_AND_FORGET);
        WdfRequestFormatRequestUsingCurrentType(request);
        if (!WdfRequestSend(request, WdfDeviceGetIoTarget(device), &options))
            WdfRequestComplete(request, WdfRequestGetStatus(request));
        return;
    }
    PCONNECT_DATA connection;
    if (WdfRequestGetRequestorMode(request) != KernelMode ||
        !NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, sizeof(*connection),
                                                   (PVOID *)&connection, NULL)) ||
        !connection->ClassDeviceObject || !connection->ClassService) {
        WdfRequestComplete(request, STATUS_INVALID_PARAMETER);
        return;
    }
    KIRQL irql;
    KeAcquireSpinLock(&self->Lock, &irql);
    if (self->Parent.ClassService) {
        KeReleaseSpinLock(&self->Lock, irql);
        WdfRequestComplete(request, STATUS_SHARING_VIOLATION);
        return;
    }
    self->Parent = *connection;
    connection->ClassDeviceObject = WdfDeviceWdmGetDeviceObject(device);
    connection->ClassService = (PVOID)UsAccessory;
    KeReleaseSpinLock(&self->Lock, irql);
    WdfRequestFormatRequestUsingCurrentType(request);
    WdfRequestSetCompletionRoutine(request, UsConnected, connection);
    if (!WdfRequestSend(request, WdfDeviceGetIoTarget(device), WDF_NO_SEND_OPTIONS)) {
        NTSTATUS failure = WdfRequestGetStatus(request);
        UsSetConnected(self, failure, connection);
        WdfRequestComplete(request, failure);
    }
}
