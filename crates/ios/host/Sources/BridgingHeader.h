#ifndef Tcode_BridgingHeader_h
#define Tcode_BridgingHeader_h

#include <stddef.h>
#include <stdint.h>

void tcode_ios_start(void);
void tcode_ios_appearance_changed(uint8_t dark);
void tcode_ios_speech_event(uint64_t id, uint32_t kind, const uint8_t *bytes, size_t length);
void tcode_ios_speech_availability_changed(void);
void tcode_ios_microphone_opened(uint64_t id, double sample_rate);
void tcode_ios_microphone_heard(uint64_t id, const float *samples, size_t length);
void tcode_ios_microphone_ended(uint64_t id, uint8_t denied, const uint8_t *bytes, size_t length);
void tcode_ios_network_changed(void);
uint8_t tcode_ios_can_swipe_back(void);
void tcode_ios_edge_back(uint8_t phase, float travel, float velocity);
void tcode_ios_browse_found(uint64_t request, const uint8_t *id_bytes,
                            size_t id_length, const uint8_t *address_bytes,
                            size_t address_length);
void tcode_ios_camera_scan_completed(uint64_t request_id,
                                     const uint8_t *value_bytes,
                                     size_t value_length,
                                     const uint8_t *error_bytes,
                                     size_t error_length);
void tcode_ios_picked_bytes(uint64_t request_id, const uint8_t *name_bytes,
                            size_t name_length, const uint8_t *mime_bytes,
                            size_t mime_length, const uint8_t *data,
                            size_t data_length);
void tcode_ios_picked_file(uint64_t request_id, const uint8_t *name_bytes,
                           size_t name_length, int32_t fd, uint64_t size);
void tcode_ios_pick_failed(uint64_t request_id, const uint8_t *name_bytes,
                           size_t name_length, const uint8_t *error_bytes,
                           size_t error_length);
void tcode_ios_pick_finished(uint64_t request_id, const uint8_t *error_bytes,
                             size_t error_length);
void tcode_ios_save_finished(uint64_t request_id, uint8_t saved,
                             const uint8_t *error_bytes, size_t error_length);

#endif
