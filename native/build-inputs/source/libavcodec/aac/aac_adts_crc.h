/*
 * Bounded packet-local AAC-LC ADTS checksum verification.
 *
 * This file is part of FFmpeg.
 *
 * FFmpeg is free software; you can redistribute it and/or
 * modify it under the terms of the GNU Lesser General Public
 * License as published by the Free Software Foundation; either
 * version 2.1 of the License, or (at your option) any later version.
 *
 * FFmpeg is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU
 * Lesser General Public License for more details.
 *
 * You should have received a copy of the GNU Lesser General Public
 * License along with FFmpeg; if not, write to the Free Software
 * Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA
 */
#ifndef AVCODEC_AAC_ADTS_CRC_H
#define AVCODEC_AAC_ADTS_CRC_H

#include <stdint.h>
#include <stddef.h>
#include <string.h>

/* One original packet borrow. No descriptor array, copy, heap or history. */
typedef struct AACADTSCRC {
    const uint8_t *data;
    uint32_t bits;
    uint32_t cursor;
    uint32_t work;
    uint32_t budget;
    uint16_t expected;
    uint16_t value;
    uint8_t active;
    uint8_t failed;
    uint8_t verified;
    uint8_t reserved;
} AACADTSCRC;

static inline void ff_aac_adts_crc_clear(AACADTSCRC *s)
{
    memset(s, 0, sizeof(*s));
}

static inline int aac_adts_crc_fail(AACADTSCRC *s)
{
    s->failed = 1;
    s->data = NULL;
    return -1;
}

static inline int aac_adts_crc_bit(AACADTSCRC *s, unsigned bit)
{
    unsigned feedback;
    if (s->failed || s->verified || !s->active || s->work >= s->budget)
        return aac_adts_crc_fail(s);
    s->work++;
    feedback = (s->value >> 15) ^ bit;
    s->value = (uint16_t)((s->value << 1) ^ (feedback ? 0x8005 : 0));
    return 0;
}

/* width==0 is a complete PCE/DSE span; bounded audio spans are zero-padded.
 * Bounds are established before the first packet read, even for short spans. */
static inline int aac_adts_crc_fold(AACADTSCRC *s, uint32_t start,
                                    uint32_t end, uint32_t width)
{
    uint32_t actual, count, i;
    if (s->failed || s->verified || !s->data || end < start || end > s->bits)
        return aac_adts_crc_fail(s);
    actual = end - start;
    count = width ? width : actual;
    if (s->work > s->budget || count > s->budget - s->work)
        return aac_adts_crc_fail(s);
    for (i = 0; i < count; i++) {
        unsigned bit = i < actual ?
            (s->data[(start + i) >> 3] >> (7 - ((start + i) & 7))) & 1 : 0;
        if (aac_adts_crc_bit(s, bit) < 0)
            return -1;
    }
    return 0;
}

/* Called only after the native ADTS parser authenticates the same complete
 * original physical frame. -2 denotes a separately unsupported profile. */
static inline int ff_aac_adts_crc_init(AACADTSCRC *s, const uint8_t *data,
                                      uint32_t bytes)
{
    uint32_t declared;
    ff_aac_adts_crc_clear(s);
    if (!data || bytes < 9 || bytes > 8191)
        return aac_adts_crc_fail(s);
    declared = ((uint32_t)(data[3] & 3) << 11) |
               ((uint32_t)data[4] << 3) | (data[5] >> 5);
    if (data[0] != 0xff || (data[1] & 0xf7) != 0xf0 ||
        declared != bytes || ((data[2] >> 2) & 15) > 12)
        return aac_adts_crc_fail(s);
    if ((data[2] >> 6) != 1 || (data[6] & 3) != 0)
        return -2;
    s->data = data;
    s->bits = bytes * 8;
    s->cursor = 72;
    s->budget = 56 + s->bits + 320 * (s->bits / 3);
    s->expected = (uint16_t)((data[7] << 8) | data[8]);
    s->value = 0xffff;
    s->active = 1;
    return aac_adts_crc_fold(s, 0, 56, 0);
}

/* Successful native syntax supplies every endpoint. Regions from distinct
 * outer elements are ordered and separated by their three-bit element ID. */
static inline int ff_aac_adts_crc_region(AACADTSCRC *s, uint32_t start,
                                        uint32_t end, uint32_t width)
{
    if (!s->active && !s->failed)
        return 0;
    if (s->failed || s->verified || start < s->cursor + 3 ||
        (width != 0 && width != 192))
        return aac_adts_crc_fail(s);
    if (aac_adts_crc_fold(s, start, end, width) < 0)
        return -1;
    s->cursor = end;
    return 0;
}

/* CPE's second global_gain is supplied by the existing second ICS call.
 * This is the only permitted overlap: region1 then the nested region2,
 * through the same successful pair end. It is never derived as start+192. */
static inline int ff_aac_adts_crc_pair(AACADTSCRC *s, uint32_t start,
                                      uint32_t second, uint32_t end)
{
    if (!s->active && !s->failed)
        return 0;
    if (s->failed || s->verified || start < s->cursor + 3 ||
        second <= start || second > end)
        return aac_adts_crc_fail(s);
    if (aac_adts_crc_fold(s, start, end, 192) < 0 ||
        aac_adts_crc_fold(s, second, end, 128) < 0)
        return -1;
    s->cursor = end;
    return 0;
}

/* TYPE_END and native profile/grammar checks precede this operation. This
 * owns checksum verification, not a replacement parser for uncovered bits. */
static inline int ff_aac_adts_crc_finish(AACADTSCRC *s, uint32_t end)
{
    if (!s->active && !s->failed)
        return 0;
    if (s->failed || s->verified || !s->data || end < s->cursor + 3 ||
        end > s->bits || s->value != s->expected)
        return aac_adts_crc_fail(s);
    s->verified = 1;
    s->data = NULL;
    return 0;
}
#endif
