// SPDX-License-Identifier: AGPL-3.0-only
package main

import (
	"bytes"
	"encoding/binary"
	"reflect"
	"testing"
)

func TestRandomSamplesDrawFromRemainingSeconds(t *testing.T) {
	for _, example := range []struct {
		first, second uint16
		labels        []string
	}{
		{0, 301, []string{"random", "", "random"}},
		{1, 0, []string{"random", "random", "lower coverage"}},
		{300, 0, []string{"random", "random", "lower coverage"}},
		{301, 1, []string{"lower coverage", "random", "random"}},
		{600, 1, []string{"lower coverage", "random", "random"}},
	} {
		ranges := []rangeView{
			{StartS: 10, EndS: 11},
			{StartS: 20, EndS: 320, Human: true},
			{StartS: 400, EndS: 700},
		}
		var draws [4]byte
		binary.BigEndian.PutUint16(draws[:2], example.first)
		binary.BigEndian.PutUint16(draws[2:], example.second)
		recorded, err := selectSamples(ranges, bytes.NewReader(draws[:]))
		if err != nil {
			t.Fatal(err)
		}
		if !reflect.DeepEqual(recorded, []int64{int64(example.first), int64(example.second)}) {
			t.Fatalf("recorded offsets %v, want %d and %d", recorded, example.first, example.second)
		}
		labels := []string{ranges[0].Sample, ranges[1].Sample, ranges[2].Sample}
		if !reflect.DeepEqual(labels, example.labels) {
			t.Fatalf("draws %d, %d: %v, want %v", example.first, example.second, labels, example.labels)
		}
	}
}
