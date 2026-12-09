@check_pr_4861
Feature: Check that PR 4861 does not regress

	Scenario: <FlatRoutes> keeps a newer route when the initial lazy route finishes late
		Given I load the path /4861/flat/c
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button navigate_b
		And I wait 200ms
		Then I see race_view has the text B
		When I click the button release
		And I wait 200ms
		Then I see race_view has the text B
		And I see the path is /4861/flat/b

	Scenario: <Routes> renders a newer route while the initial lazy route is pending
		Given I load the path /4861/nested/c
		When I wait 500ms
		And I click the button mount
		And I wait 200ms
		And I click the button navigate_b
		And I wait 200ms
		Then I see race_view has the text B
		When I click the button release
		And I wait 200ms
		Then I see race_view has the text B
		And I see the path is /4861/nested/b
