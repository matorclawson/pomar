package serviceupgrade

import (
	"context"
	"errors"
	"reflect"
	"strings"
	"testing"
)

type fakeDriver struct {
	events  []string
	fail    string
	changed bool
	reads   int
	j       Journal
}

func (f *fakeDriver) event(name string) error {
	f.events = append(f.events, name)
	if f.fail == name {
		return errors.New("synthetic failure")
	}
	return nil
}
func (f *fakeDriver) Check(context.Context) error { return f.event("check") }
func (f *fakeDriver) SigningPolicy() string       { return "internal_certificate" }
func (f *fakeDriver) Observe(context.Context) (Observation, error) {
	f.reads++
	if err := f.event("observe"); err != nil {
		return Observation{}, err
	}
	o := Observation{Pin: "baseline", History: "history", KeyID: "key", PID: 123, Birth: "original-birth"}
	if f.changed && f.reads > 1 {
		o.Birth = "reused-pid"
	}
	return o, nil
}
func (f *fakeDriver) Archive(context.Context, Observation) (string, error) {
	return "synthetic-private-archive", f.event("archive")
}
func (f *fakeDriver) Save(j Journal) error                      { f.j = j; return f.event("save:" + j.Phase) }
func (f *fakeDriver) Fence(context.Context) error               { return f.event("fence") }
func (f *fakeDriver) Stop(context.Context, Observation) error   { return f.event("stop") }
func (f *fakeDriver) Replace(context.Context) error             { return f.event("replace") }
func (f *fakeDriver) Start(context.Context) error               { return f.event("start") }
func (f *fakeDriver) Verify(context.Context, Observation) error { return f.event("verify") }
func (f *fakeDriver) Open(context.Context) error                { return f.event("open") }
func (f *fakeDriver) Restore(context.Context, Journal) error    { return f.event("restore") }

func contains(events []string, name string) bool {
	for _, s := range events {
		if s == name {
			return true
		}
	}
	return false
}

func TestCheckDoesNotCreateAnArchiveOrChangeTheService(t *testing.T) {
	f := &fakeDriver{}
	if _, err := Inspect(context.Background(), f); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(f.events, []string{"check", "observe"}) {
		t.Fatal(f.events)
	}
}

func TestPIDReuseRefusesStopAndReplacement(t *testing.T) {
	f := &fakeDriver{changed: true}
	j, err := Apply(context.Background(), f, "frozen-manifest")
	if err == nil || j.Phase != "stopping" || contains(f.events, "stop") || contains(f.events, "replace") || contains(f.events, "open") {
		t.Fatalf("unsafe identity transition: %v %v", f.events, err)
	}
}

func TestFailedPostInstallCheckCannotReopenAdmission(t *testing.T) {
	f := &fakeDriver{fail: "verify"}
	j, err := Apply(context.Background(), f, "frozen-manifest")
	if err == nil || j.Phase != "verifying" || contains(f.events, "open") || f.j.Archive == "" {
		t.Fatalf("post-install failure was hidden: %v %v", f.events, err)
	}
}

func TestEveryEffectHasDurableIntentFirst(t *testing.T) {
	f := &fakeDriver{}
	j, err := Apply(context.Background(), f, "frozen-manifest")
	if err != nil || j.Phase != "complete" {
		t.Fatal(j, err)
	}
	for _, pair := range [][2]string{{"fencing", "fence"}, {"stopping", "stop"}, {"installing", "replace"}, {"starting", "start"}, {"verifying", "verify"}, {"opening", "open"}} {
		intent, effect := -1, -1
		for i, event := range f.events {
			if event == "save:"+pair[0] {
				intent = i
			}
			if event == pair[1] {
				effect = i
			}
		}
		if intent < 0 || effect <= intent {
			t.Fatal(pair, f.events)
		}
	}
}

func TestJournalFailureDoesNotPerformItsEffect(t *testing.T) {
	f := &fakeDriver{fail: "save:installing"}
	if _, err := Apply(context.Background(), f, "frozen-manifest"); err == nil || contains(f.events, "replace") || contains(f.events, "open") {
		t.Fatal(f.events, err)
	}
}

func TestRollbackRequiresTheOriginalBindingAndVerifiedBaseline(t *testing.T) {
	j := Journal{Schema: "pomar.service-upgrade-journal/v1", ManifestSHA: "original", Phase: "installing", Archive: "retained-archive", SigningPolicy: "internal_certificate"}
	f := &fakeDriver{}
	if _, err := Rollback(context.Background(), f, j, "different"); err == nil || len(f.events) != 0 {
		t.Fatal(f.events, err)
	}
	f = &fakeDriver{fail: "verify"}
	if _, err := Rollback(context.Background(), f, j, "original"); err == nil || contains(f.events, "open") {
		t.Fatal(f.events, err)
	}
	f = &fakeDriver{}
	got, err := Rollback(context.Background(), f, j, "original")
	if err != nil || got.Phase != "rolled-back" || !contains(f.events, "restore") || !contains(f.events, "open") {
		t.Fatal(got, f.events, err)
	}
}
func TestCompletionJournalFailureReportsThatAdmissionAlreadyOpened(t *testing.T) {
	f := &fakeDriver{fail: "save:complete"}
	j, e := Apply(context.Background(), f, "original")
	if e == nil || j.Phase != "complete" || !contains(f.events, "open") || !strings.Contains(e.Error(), "admission reopened") {
		t.Fatal(j, e, f.events)
	}
}

func TestJournalRetainsSigningPolicyAndRollbackRefusesAnotherPolicy(t *testing.T) {
	f := &fakeDriver{}
	j, err := Apply(context.Background(), f, "original")
	if err != nil || j.SigningPolicy != "internal_certificate" || f.j.SigningPolicy != j.SigningPolicy {
		t.Fatal(j, f.j, err)
	}
	j.SigningPolicy = "development_transition"
	f = &fakeDriver{}
	if _, err := Rollback(context.Background(), f, j, "original"); err == nil || len(f.events) != 0 {
		t.Fatal("rollback policy mismatch allowed effects", f.events, err)
	}
}

func TestMigrationRecoversOriginalServiceAtEachPostStopFailure(t *testing.T) {
	for _, point := range []string{
		"save:stopping", "stop", "save:installing", "replace", "save:starting", "start",
		"save:verifying", "verify", "save:opening",
	} {
		t.Run(point, func(t *testing.T) {
			var recovery fakeDriver
			forward := &fakeDriver{fail: point}
			j, err := apply(context.Background(), forward, "frozen", func(ctx context.Context, failed Journal) (Journal, error) {
				if failed.Archive != forward.j.Archive || failed.Before != forward.j.Before {
					t.Fatal("recovery lost the original archive")
				}
				return Rollback(ctx, &recovery, failed, "frozen")
			})
			want := []string{"check", "save:rolling-back", "fence", "restore", "start", "verify", "open", "save:rolled-back"}
			if err == nil || !strings.Contains(err.Error(), "original service restored and verified") ||
				j.Phase != "rolled-back" || !reflect.DeepEqual(recovery.events, want) {
				t.Fatalf("failure %s did not restore and verify the legacy service: %v, %v, %v", point, j, err, recovery.events)
			}
		})
	}
}

type canceledMigration struct {
	fakeDriver
	cancel context.CancelFunc
}

func (f *canceledMigration) Replace(ctx context.Context) error {
	f.cancel()
	return ctx.Err()
}

func TestMigrationRecoveryHasItsOwnDeadlineAndRetainsBothErrors(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	forward := &canceledMigration{cancel: cancel}
	unproven := errors.New("writer custody unproven")
	j, err := apply(ctx, forward, "frozen", func(recovery context.Context, failed Journal) (Journal, error) {
		if _, ok := recovery.Deadline(); !ok || recovery.Err() != nil {
			t.Fatal("recovery inherited cancellation or has no deadline")
		}
		return failed, unproven
	})
	if !errors.Is(err, context.Canceled) || !errors.Is(err, unproven) || j.Phase != "installing" {
		t.Fatalf("failed recovery lost the outcomes: %v, %v", j, err)
	}
}

func TestMigrationDoesNotAutoRecoverAfterAdmissionMayHaveOpened(t *testing.T) {
	for _, point := range []string{"open", "save:complete"} {
		t.Run(point, func(t *testing.T) {
			f := &fakeDriver{fail: point}
			called := false
			j, err := apply(context.Background(), f, "frozen", func(context.Context, Journal) (Journal, error) {
				called = true
				return Journal{}, nil
			})
			if err == nil || called || !contains(f.events, "open") || !strings.Contains(err.Error(), "admission must be reconciled") {
				t.Fatalf("uncertain admission was auto-recovered: journal=%+v events=%v err=%v", j, f.events, err)
			}
		})
	}
}

func TestMigrationDoesNotRecoverBeforeStoppingPhase(t *testing.T) {
	f := &fakeDriver{fail: "fence"}
	if _, err := apply(context.Background(), f, "frozen", func(context.Context, Journal) (Journal, error) {
		t.Fatal("recovery attempted before stopping phase")
		return Journal{}, nil
	}); err == nil {
		t.Fatal("pre-stop failure was hidden")
	}
}

func TestInvalidBackupRefusesAllServiceEffects(t *testing.T) {
	f := &fakeDriver{fail: "archive"}
	if _, err := Apply(context.Background(), f, "frozen-manifest"); err == nil {
		t.Fatal("archive failure accepted")
	}
	if !reflect.DeepEqual(f.events, []string{"check", "observe", "archive"}) {
		t.Fatalf("service effect after archive failure: %v", f.events)
	}
}
