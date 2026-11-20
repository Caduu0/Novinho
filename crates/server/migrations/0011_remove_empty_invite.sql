-- Um deploy sem BOOTSTRAP_INVITE criou um convite com código vazio (não dá para revogar pela interface
-- e qualquer pessoa poderia usá-lo). Remove-o.
DELETE FROM invites WHERE btrim(code) = '';
