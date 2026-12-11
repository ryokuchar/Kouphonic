#define KP_RO_UTIL_QUERY_BUILD
/*
 * copyright (c) 2009 Michael Niedermayer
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
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * Lesser General Public License for more details.
 *
 * You should have received a copy of the GNU Lesser General Public
 * License along with FFmpeg; if not, write to the Free Software
 * Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA
 */

#include <inttypes.h>
#include <stdio.h>
#include <string.h>

#include "avassert.h"
#include "avstring.h"
#include "dict.h"
#include "error.h"
#include "mem.h"
#include "bprint.h"
/* GPL-3.0-only. Refuse known owned payload before any generic field access. */
#include "owned_guard.h"
#define KG(p,n) kp_owned_guard_v1((uintptr_t)(p),(n))

struct AVDictionary {
    int count;
    AVDictionaryEntry *elems;
};

int av_dict_count(const AVDictionary *m)
{
    if (KG(m,1)) return 0;
    return m ? m->count : 0;
}

const AVDictionaryEntry *av_dict_iterate(const AVDictionary *m,
                                         const AVDictionaryEntry *prev)
{
    if (KG(m,1) || KG(prev,1)) return NULL;
    int i = 0;

    if (!m)
        return NULL;

    if (prev)
        i = prev - m->elems + 1;

    av_assert2(i >= 0);
    if (i >= m->count)
        return NULL;

    return &m->elems[i];
}

AVDictionaryEntry *av_dict_get(const AVDictionary *m, const char *key,
                               const AVDictionaryEntry *prev, int flags)
{
    if (KG(m,1) || KG(key,1) || KG(prev,1)) return NULL;
    const AVDictionaryEntry *entry = prev;
    unsigned int j;

    if (!key)
        return NULL;

    while ((entry = av_dict_iterate(m, entry))) {
        const char *s = entry->key;
        if (flags & AV_DICT_MATCH_CASE)
            for (j = 0; s[j] == key[j] && key[j]; j++)
                ;
        else
            for (j = 0; av_toupper(s[j]) == av_toupper(key[j]) && key[j]; j++)
                ;
        if (key[j])
            continue;
        if (s[j] && !(flags & AV_DICT_IGNORE_SUFFIX))
            continue;
        return (AVDictionaryEntry *)entry;
    }
    return NULL;
}

int av_dict_set(AVDictionary **pm, const char *key, const char *value,
                int flags)
{
    if (KG(pm,sizeof(*pm)) || KG(*pm,1) || KG(key,1) || KG(value,1)) return AVERROR(EINVAL);
    AVDictionary *m = *pm;
    AVDictionaryEntry *tag = NULL;
    char *copy_key = NULL, *copy_value = NULL;
    int err;

    if (flags & AV_DICT_DONT_STRDUP_VAL)
        copy_value = (void *)value;
    else if (value)
        copy_value = av_strdup(value);
    if (!key) {
        err = AVERROR(EINVAL);
        goto err_out;
    }
    if (flags & AV_DICT_DONT_STRDUP_KEY)
        copy_key = (void *)key;
    else
        copy_key = av_strdup(key);
    if (!copy_key || (value && !copy_value))
        goto enomem;

    if (!(flags & AV_DICT_MULTIKEY)) {
        tag = av_dict_get(m, key, NULL, flags);
    } else if (flags & AV_DICT_DEDUP) {
        while ((tag = av_dict_get(m, key, tag, flags))) {
            if ((!value && !tag->value) ||
                (value && tag->value && !strcmp(value, tag->value))) {
                av_free(copy_key);
                av_free(copy_value);
                return 0;
            }
        }
    }
    if (!m)
        m = *pm = av_mallocz(sizeof(*m));
    if (!m)
        goto enomem;

    if (tag) {
        if (flags & AV_DICT_DONT_OVERWRITE) {
            av_free(copy_key);
            av_free(copy_value);
            return 0;
        }
        if (copy_value && flags & AV_DICT_APPEND) {
            size_t oldlen = strlen(tag->value);
            size_t new_part_len = strlen(copy_value);
            size_t len = oldlen + new_part_len + 1;
            char *newval = av_realloc(tag->value, len);
            if (!newval)
                goto enomem;
            memcpy(newval + oldlen, copy_value, new_part_len + 1);
            av_freep(&copy_value);
            copy_value = newval;
        } else
            av_free(tag->value);
        av_free(tag->key);
        *tag = m->elems[--m->count];
    } else if (copy_value) {
        AVDictionaryEntry *tmp = av_realloc_array(m->elems,
                                                  m->count + 1, sizeof(*m->elems));
        if (!tmp)
            goto enomem;
        m->elems = tmp;
    }
    if (copy_value) {
        m->elems[m->count].key = copy_key;
        m->elems[m->count].value = copy_value;
        m->count++;
    } else {
        err = 0;
        goto end;
    }

    return 0;

enomem:
    err = AVERROR(ENOMEM);
err_out:
    av_free(copy_value);
end:
    if (m && !m->count) {
        av_freep(&m->elems);
        av_freep(pm);
    }
    av_free(copy_key);
    return err;
}

int av_dict_set_int(AVDictionary **pm, const char *key, int64_t value,
                int flags)
{
    if (KG(pm,sizeof(*pm)) || KG(*pm,1) || KG(key,1)) return AVERROR(EINVAL);
    char valuestr[22];
    snprintf(valuestr, sizeof(valuestr), "%"PRId64, value);
    flags &= ~AV_DICT_DONT_STRDUP_VAL;
    return av_dict_set(pm, key, valuestr, flags);
}

static int parse_key_value_pair(AVDictionary **pm, const char **buf,
                                const char *key_val_sep, const char *pairs_sep,
                                int flags)
{
    char *key = av_get_token(buf, key_val_sep);
    char *val = NULL;
    int ret;

    if (key && *key && strspn(*buf, key_val_sep)) {
        (*buf)++;
        val = av_get_token(buf, pairs_sep);
    }

    if (key && *key && val && *val)
        ret = av_dict_set(pm, key, val, flags);
    else
        ret = AVERROR(EINVAL);

    av_freep(&key);
    av_freep(&val);

    return ret;
}

int av_dict_parse_string(AVDictionary **pm, const char *str,
                         const char *key_val_sep, const char *pairs_sep,
                         int flags)
{
    int ret;

    if (KG(pm,sizeof(*pm)) || KG(*pm,1) || KG(str,1) || KG(key_val_sep,1) || KG(pairs_sep,1)) return AVERROR(EINVAL);
    if (!str)
        return 0;

    /* ignore STRDUP flags */
    flags &= ~(AV_DICT_DONT_STRDUP_KEY | AV_DICT_DONT_STRDUP_VAL);

    while (*str) {
        if ((ret = parse_key_value_pair(pm, &str, key_val_sep, pairs_sep, flags)) < 0)
            return ret;

        if (*str)
            str++;
    }

    return 0;
}

void av_dict_free(AVDictionary **pm)
{
    if (KG(pm,sizeof(*pm)) || KG(*pm,1)) return;
    AVDictionary *m = *pm;

    if (m) {
        while (m->count--) {
            av_freep(&m->elems[m->count].key);
            av_freep(&m->elems[m->count].value);
        }
        av_freep(&m->elems);
    }
    av_freep(pm);
}

int av_dict_copy(AVDictionary **dst, const AVDictionary *src, int flags)
{
    if (KG(dst,sizeof(*dst)) || KG(*dst,1) || KG(src,1)) return AVERROR(EINVAL);
    const AVDictionaryEntry *t = NULL;

    while ((t = av_dict_iterate(src, t))) {
        int ret = av_dict_set(dst, t->key, t->value, flags);
        if (ret < 0)
            return ret;
    }

    return 0;
}

int av_dict_get_string(const AVDictionary *m, char **buffer,
                       const char key_val_sep, const char pairs_sep)
{
    if (KG(m,1) || KG(buffer,sizeof(*buffer))) return AVERROR(EINVAL);
    const AVDictionaryEntry *t = NULL;
    AVBPrint bprint;
    int cnt = 0;
    char special_chars[] = {pairs_sep, key_val_sep, '\0'};

    if (!buffer || pairs_sep == '\0' || key_val_sep == '\0' || pairs_sep == key_val_sep ||
        pairs_sep == '\\' || key_val_sep == '\\')
        return AVERROR(EINVAL);

    if (!av_dict_count(m)) {
        *buffer = av_strdup("");
        return *buffer ? 0 : AVERROR(ENOMEM);
    }

    av_bprint_init(&bprint, 64, AV_BPRINT_SIZE_UNLIMITED);
    while ((t = av_dict_iterate(m, t))) {
        if (cnt++)
            av_bprint_append_data(&bprint, &pairs_sep, 1);
        av_bprint_escape(&bprint, t->key, special_chars, AV_ESCAPE_MODE_BACKSLASH, 0);
        av_bprint_append_data(&bprint, &key_val_sep, 1);
        av_bprint_escape(&bprint, t->value, special_chars, AV_ESCAPE_MODE_BACKSLASH, 0);
    }
    return av_bprint_finalize(&bprint, buffer);
}

/* GPL-3.0-only project-owned fixed literal packing/checking. No AV layout
 * crosses translation-unit/private API boundaries or enters Rust. */
void kp_owned_dict_sizes_v1(uint64_t *v){v[0]=sizeof(AVDictionary);v[1]=sizeof(AVDictionaryEntry);}
int kp_owned_dict_pack_v1(uintptr_t header,uintptr_t array,uintptr_t key,uintptr_t value,uint32_t pack){
 AVDictionary *d=(AVDictionary *)header;AVDictionaryEntry *e=(AVDictionaryEntry *)array;
 if(sizeof(*d)!=16||sizeof(*e)!=16||!d||!e||!key||!value)return 0;
 if(pack){d->count=1;d->elems=e;e->key=(char *)key;e->value=(char *)value;}
 return d->count==1&&d->elems==e&&e->key==(char *)key&&e->value==(char *)value&&
  !memcmp((void *)key,"ignore_editlist",16)&&!memcmp((void *)value,"1",2);
}

/* GPL-3.0-only. Compiler-owned private/control layout, exact version1 schema. */
#include "kp_reqopt_v1.h"
__declspec(dllexport) uint32_t kp_reqopt_dict_sizes_v1(uint64_t *out,uint32_t n){
 const uint64_t v[36]={1,36,sizeof(AVDictionary),_Alignof(AVDictionary),sizeof(AVDictionaryEntry),_Alignof(AVDictionaryEntry),sizeof(KPRoCapV1),sizeof(KPRoRefV1),sizeof(KPRoEventV1),sizeof(KPRoOutcomeV1),sizeof(KPRoRootV1),sizeof(KPRoDictV1),sizeof(KPRoEntryV1),sizeof(KPRoFaultV1),sizeof(KPRoWorkV1),sizeof(KPRoPageAnchorV1),sizeof(KPRoHostAnchorV1),sizeof(KPRoRegistryV1),sizeof(KPRoPageCoreV1),sizeof(KPRoPageV1),sizeof(KPRoOpenResultV1),offsetof(KPRoHostAnchorV1,roots),offsetof(KPRoPageCoreV1,dictionaries),offsetof(KPRoCapV1,constructor_serial),16,2,3,12,13,13,sizeof(KPRoExecV1),0,sizeof(KPRoRelevantStampV1),sizeof(KPRoPageJournalV1),offsetof(KPRoExecV1,scratch),offsetof(KPRoExecV1,page_journal)};
 if(!out||n!=36)return 2;memcpy(out,v,sizeof(v));return 0;
}
