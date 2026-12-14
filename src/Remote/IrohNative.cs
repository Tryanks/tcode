using System.Runtime.InteropServices;

namespace Tcode.Remote;

internal static partial class IrohNative
{
    private const string Library = "iroh_ffi";
    static IrohNative()
    {
        if (OperatingSystem.IsIOS())
            NativeLibrary.SetDllImportResolver(typeof(IrohNative).Assembly,
                (name, _, _) => name == Library ? NativeLibrary.GetMainProgramHandle() : 0);
    }

    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_uniffi_contract_version", CallingConvention = CallingConvention.Cdecl)]
    internal static extern uint UniffiContractVersion();
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rustbuffer_alloc", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer RustbufferAlloc(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rustbuffer_free", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustbufferFree(NativeBuffer arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_endpointbuilder_new", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong BuilderNew(ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_alpns", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void BuilderAlpns(ulong arg0, NativeBuffer arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_apply_minimal", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void BuilderApplyMinimal(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_bind", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong BuilderBind(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_bind_addr", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void BuilderBindAddr(ulong arg0, NativeBuffer arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_relay_mode", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void BuilderRelayMode(ulong arg0, ulong arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointbuilder_secret_key", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void BuilderSecretKey(ulong arg0, NativeBuffer arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_relaymode_custom", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong RelayModeCustom(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_relaymode_disabled", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong RelayModeDisabled(ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_relaymap_empty", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong RelayMapEmpty(ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_relaymap_insert", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RelayMapInsert(ulong arg0, NativeBuffer arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_close", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointClose(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_addr", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointAddr(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_bound_sockets", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer EndpointBoundSockets(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_connect", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointConnect(ulong arg0, ulong arg1, NativeBuffer arg2);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_accept_next", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointAcceptNext(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_insert_relay", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointInsertRelay(ulong arg0, NativeBuffer arg1);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_remove_relay", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointRemoveRelay(ulong arg0, NativeBuffer arg1);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpoint_online", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointOnline(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_incoming_accept", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong IncomingAccept(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_accepting_connect", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong AcceptingConnect(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_alpn", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer ConnectionAlpn(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_close", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ConnectionClose(ulong arg0, long arg1, NativeBuffer arg2, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_closed", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong ConnectionClosed(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_accept_bi", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong ConnectionAcceptBi(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_open_bi", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong ConnectionOpenBi(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_paths", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer ConnectionPaths(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_remote_id", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong ConnectionRemoteId(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_set_max_concurrent_bi_streams", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ConnectionSetMaxConcurrentBiStreams(ulong arg0, ulong arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_connection_set_max_concurrent_uni_streams", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void ConnectionSetMaxConcurrentUniStreams(ulong arg0, ulong arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_bistream_recv", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong BiStreamRecv(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_bistream_send", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong BiStreamSend(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_recvstream_read", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong RecvStreamRead(ulong arg0, uint arg1);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_sendstream_finish", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SendStreamFinish(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_sendstream_stopped", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SendStreamStopped(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_sendstream_write_all", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SendStreamWriteAll(ulong arg0, NativeBuffer arg1);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_secretkey_from_bytes", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SecretKeyFromBytes(NativeBuffer arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_secretkey_public", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SecretKeyPublic(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_secretkey_sign", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SecretKeySign(ulong arg0, NativeBuffer arg1, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_signature_from_bytes", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong SignatureFromBytes(NativeBuffer arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_signature_to_bytes", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer SignatureToBytes(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_endpointid_from_bytes", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointIdFromBytes(NativeBuffer arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointid_to_bytes", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer EndpointIdToBytes(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointid_verify", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void EndpointIdVerify(ulong arg0, NativeBuffer arg1, ulong arg2, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_constructor_endpointaddr_new", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong EndpointAddrNew(ulong arg0, NativeBuffer arg1, NativeBuffer arg2, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointaddr_direct_addresses", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer EndpointAddrDirectAddresses(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_endpointaddr_relay_url", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer EndpointAddrRelayUrl(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_method_iroherror_message", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer ErrorMessage(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_poll_u64", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFuturePollU64(ulong arg0, nint arg1, ulong arg2);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_complete_u64", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong RustFutureCompleteU64(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_cancel_u64", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureCancelU64(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_free_u64", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureFreeU64(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_poll_rust_buffer", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFuturePollRustBuffer(ulong arg0, nint arg1, ulong arg2);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_complete_rust_buffer", CallingConvention = CallingConvention.Cdecl)]
    internal static extern NativeBuffer RustFutureCompleteRustBuffer(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_cancel_rust_buffer", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureCancelRustBuffer(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_free_rust_buffer", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureFreeRustBuffer(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_poll_void", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFuturePollVoid(ulong arg0, nint arg1, ulong arg2);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_complete_void", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureCompleteVoid(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_cancel_void", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureCancelVoid(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_free_void", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureFreeVoid(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_poll_i8", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFuturePollI8(ulong arg0, nint arg1, ulong arg2);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_complete_i8", CallingConvention = CallingConvention.Cdecl)]
    internal static extern sbyte RustFutureCompleteI8(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_cancel_i8", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureCancelI8(ulong arg0);
    [DllImport(Library, EntryPoint = "ffi_iroh_ffi_rust_future_free_i8", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void RustFutureFreeI8(ulong arg0);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_endpointbuilder", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneBuilder(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_endpointbuilder", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeBuilder(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_endpoint", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneEndpoint(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_endpoint", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeEndpoint(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_endpointaddr", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneEndpointAddr(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_endpointaddr", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeEndpointAddr(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_connection", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneConnection(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_connection", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeConnection(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_sendstream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneSendStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_sendstream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeSendStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_recvstream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneRecvStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_recvstream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeRecvStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_bistream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneBiStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_bistream", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeBiStream(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_clone_relaymap", CallingConvention = CallingConvention.Cdecl)]
    internal static extern ulong CloneRelayMap(ulong arg0, ref Status status);
    [DllImport(Library, EntryPoint = "uniffi_iroh_ffi_fn_free_relaymap", CallingConvention = CallingConvention.Cdecl)]
    internal static extern void FreeRelayMap(ulong arg0, ref Status status);
}
