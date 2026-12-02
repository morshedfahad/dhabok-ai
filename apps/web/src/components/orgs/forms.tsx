"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useRef, useState, type FormEvent } from "react";

import { FormAlert } from "@/components/forms/form-alert";
import { formString, useApiForm } from "@/components/forms/use-api-form";
import { Alert } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { SelectField, TextField } from "@/components/ui/field";
import { apiCall } from "@/lib/api-client";
import { loose } from "@/lib/i18n-dynamic";
import { roleLabel } from "@/lib/roles";
import type { MemberView, TenantView, WorkspaceView } from "@/lib/types";

/** Shared submit logic: call the API, reset the form and refresh server data on success. */
function useRefreshingSubmit() {
  const router = useRouter();
  const form = useApiForm();
  const ref = useRef<HTMLFormElement>(null);

  async function run<T>(request: () => ReturnType<typeof apiCall<T>>): Promise<{ data: T } | null> {
    const result = await form.submit(request);
    if (result) {
      ref.current?.reset();
      router.refresh();
    }
    return result;
  }
  return { form, ref, run, router };
}

export function CreateOrgForm() {
  const t = useTranslations("orgs");
  const { form, ref, run, router } = useRefreshingSubmit();

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = formString(new FormData(event.currentTarget), "name");
    const created = await run(() => apiCall<TenantView>("POST", "/tenants", { name }));
    if (created) router.push(`/orgs/${created.data.id}`);
  }

  return (
    <form ref={ref} onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="name"
        label={t("orgName")}
        hint={t("orgNameHint")}
        maxLength={100}
        required
        error={form.fieldError("name")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("createOrg")}
        </Button>
      </div>
    </form>
  );
}

export function CreateWorkspaceForm({ tenantId }: { tenantId: string }) {
  const t = useTranslations("orgs");
  const { form, ref, run } = useRefreshingSubmit();

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = formString(new FormData(event.currentTarget), "name");
    await run(() => apiCall("POST", `/tenants/${tenantId}/workspaces`, { name }));
  }

  return (
    <form ref={ref} onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="name"
        label={t("workspaceName")}
        maxLength={100}
        required
        error={form.fieldError("name")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("createWorkspace")}
        </Button>
      </div>
    </form>
  );
}

export function InviteForm({
  tenantId,
  roles,
  workspaces,
}: {
  tenantId: string;
  roles: readonly string[];
  workspaces: WorkspaceView[];
}) {
  const t = useTranslations("orgs");
  const tr = loose(useTranslations("roles"));
  const { form, ref, run } = useRefreshingSubmit();
  const [sent, setSent] = useState<string | null>(null);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const email = formString(data, "email");
    const workspace = formString(data, "workspace_id");
    setSent(null);
    const ok = await run(() =>
      apiCall("POST", `/tenants/${tenantId}/invitations`, {
        email,
        role: formString(data, "role"),
        workspace_id: workspace || null,
      }),
    );
    if (ok) setSent(email);
  }

  return (
    <form ref={ref} onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      {sent ? <Alert tone="success">{t("invitationSent", { email: sent })}</Alert> : null}
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="email"
        type="email"
        label={t("inviteEmail")}
        autoComplete="off"
        inputMode="email"
        required
        error={form.fieldError("email")}
      />
      <div className="grid gap-4 md:grid-cols-2">
        <SelectField
          id="role"
          label={t("role")}
          defaultValue="member"
          error={form.fieldError("role")}
        >
          {roles.map((role) => (
            <option key={role} value={role}>
              {roleLabel(tr, role)}
            </option>
          ))}
        </SelectField>
        <SelectField id="workspace_id" label={t("scope")} hint={t("scopeHint")} defaultValue="">
          <option value="">{t("wholeOrg")}</option>
          {workspaces.map((ws) => (
            <option key={ws.id} value={ws.id}>
              {ws.name}
            </option>
          ))}
        </SelectField>
      </div>
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("sendInvitation")}
        </Button>
      </div>
    </form>
  );
}

export function RevokeInvitationButton({
  tenantId,
  invitationId,
  email,
}: {
  tenantId: string;
  invitationId: string;
  email: string;
}) {
  const t = useTranslations("orgs");
  const { form, run } = useRefreshingSubmit();

  async function revoke() {
    if (!window.confirm(t("revokeConfirm", { email }))) return;
    await run(() => apiCall("DELETE", `/tenants/${tenantId}/invitations/${invitationId}`));
  }

  return (
    <div className="flex flex-col items-start gap-2">
      <Button
        variant="outline"
        size="sm"
        onClick={revoke}
        disabled={form.pending}
        aria-label={t("revokeLabel", { email })}
      >
        {t("revoke")}
      </Button>
      {form.message ? <p className="text-danger text-sm">{form.message}</p> : null}
    </div>
  );
}

export function CreateTeamForm({
  tenantId,
  workspaceId,
}: {
  tenantId: string;
  workspaceId: string;
}) {
  const t = useTranslations("orgs");
  const { form, ref, run } = useRefreshingSubmit();

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = formString(new FormData(event.currentTarget), "name");
    await run(() =>
      apiCall("POST", `/tenants/${tenantId}/workspaces/${workspaceId}/teams`, { name }),
    );
  }

  return (
    <form ref={ref} onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="name"
        label={t("teamName")}
        maxLength={100}
        required
        error={form.fieldError("name")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("createTeam")}
        </Button>
      </div>
    </form>
  );
}

export function AddTeamMemberForm({
  tenantId,
  workspaceId,
  teamId,
  teamName,
  candidates,
}: {
  tenantId: string;
  workspaceId: string;
  teamId: string;
  teamName: string;
  candidates: MemberView[];
}) {
  const t = useTranslations("orgs");
  const { form, ref, run } = useRefreshingSubmit();
  const id = `add-${teamId}`;

  if (candidates.length === 0) return null;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const membershipId = formString(new FormData(event.currentTarget), id);
    if (!membershipId) return;
    await run(() =>
      apiCall("POST", `/tenants/${tenantId}/workspaces/${workspaceId}/teams/${teamId}/members`, {
        membership_id: membershipId,
      }),
    );
  }

  return (
    <form
      ref={ref}
      onSubmit={onSubmit}
      noValidate
      className="flex flex-col gap-3 md:flex-row md:items-end"
    >
      <div className="min-w-0 flex-1">
        <SelectField id={id} label={t("addToTeam", { team: teamName })} defaultValue="">
          <option value="" disabled>
            {t("chooseMember")}
          </option>
          {candidates.map((m) => (
            <option key={m.membership_id} value={m.membership_id}>
              {m.display_name} ({m.email})
            </option>
          ))}
        </SelectField>
      </div>
      <Button type="submit" variant="outline" disabled={form.pending}>
        {t("add")}
      </Button>
      {form.message ? <p className="text-danger text-sm md:basis-full">{form.message}</p> : null}
    </form>
  );
}
