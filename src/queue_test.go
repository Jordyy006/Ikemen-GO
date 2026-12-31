package main

import (
	"path/filepath"
	"testing"
	"time"
)

// A canceled preload must release the worker upload slots it discards,
// otherwise repeated cancels eventually block the preload workers forever.
func TestCanceledUploadQueueDoesNotDeadlock(t *testing.T) {
	s := &System{mainGoroutineID: currentGoroutineID()}
	s.mainThreadTask = make(chan func(), 4)
	s.workerTasks = make(chan func(), 2)

	for round := 0; round < 10; round++ {
		queued := make(chan struct{})
		done := make(chan struct{})
		go func() {
			s.queuePixelTask(func() {})
			s.queuePixelTask(func() {})
			close(queued)
			// The third task blocks until the main thread drains.
			s.queuePixelTask(func() {})
			close(done)
		}()
		<-queued
		s.dropCanceledLoadData()
		select {
		case <-done:
		case <-time.After(2 * time.Second):
			t.Fatalf("round %d: worker blocked after canceled load", round)
		}
	}
}

func TestAVIRecorderReportsWriteError(t *testing.T) {
	rec, err := NewAVIRecorder(filepath.Join(t.TempDir(), "t.avi"), 16, 16, 60)
	if err != nil {
		t.Fatal(err)
	}
	if err := rec.f.Close(); err != nil {
		t.Fatal(err)
	}
	if err := rec.WriteFrame([]byte{0xFF, 0xD8, 0xFF, 0xD9}); err == nil {
		t.Fatal("expected write error on a closed file")
	}
	if err := rec.Close(); err == nil {
		t.Fatal("expected close error to surface the write failure")
	}
}
