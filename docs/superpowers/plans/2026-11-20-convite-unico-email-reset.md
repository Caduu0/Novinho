# Convite único por e-mail, e-mail obrigatório e "esqueci a senha"

**Objetivo:** todo cadastro exige nome único, e-mail único e senha; convite de conta pode ser universal (N usos) ou único (1 e-mail, validade em dias); SMTP opcional envia convites e links de redefinição de senha.

## Decisões (aprovadas pelo usuário)
- Cadastro: `username` (único), `email` (único, sem confirmação), `password` (>= 8).
- Convite universal: `email IS NULL`, N usos, não expira. Convite único: `email` preenchido, 1 uso, `expires_at` (1/7/15/30 dias ou custom 1..=365).
- Convite único fixa o e-mail do cadastro (a UI trava o campo; o servidor rejeita outro e-mail).
- Só o painel admin altera username e e-mail de uma conta (dono: qualquer; admin: só membros).
- Entrega: sempre há link para copiar; "Enviar por e-mail" só se SMTP configurado.
- Esqueci a senha: `POST /auth/forgot {email}` responde sempre igual; token de 1 h, uso único, derruba sessões; página web `/reset/{token}` define a nova senha.
- SMTP por env: `SMTP_HOST`, `SMTP_PORT` (587), `SMTP_USER`, `SMTP_PASS`, `SMTP_FROM`, `SMTP_TLS` (`starttls`|`tls`|`none`), `PUBLIC_URL` (base dos links).
- Sem contas pré-criadas: o primeiro cadastro (via `BOOTSTRAP_INVITE`) vira dono. Contas de teste são só do ambiente de dev.

## Tarefas
1. Servidor: migração 0007 (users.email, invites.email, password_resets), módulo `mail`, register/convites/forgot/reset/admin PATCH, smoke com Mailpit.
2. Cliente: cadastro com e-mail (trava no convite único), "Esqueci a senha", Minha conta mostra e-mail, painel admin (convite único, editar nome/e-mail).
